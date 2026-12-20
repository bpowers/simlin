// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A person who goes on while the engine is still at what they did: a hand on
 * the diagram, a draft in the details panel, undo and redo, with every patch
 * 30 ms on its way, or refused, or applied and then not read back. The Editor
 * and the engine are real (`support/person.tsx`).
 *
 * After each, what the engine holds has to agree with itself (`agrees`), and
 * what is shown is what it holds. What one person's hand does with nothing on
 * its way is in diagram-behaviours.test.tsx.
 */

import { it, expect, beforeAll, afterEach, rs } from '@rstest/core';

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'isContentEditable', {
    configurable: true,
    get(this: HTMLElement): boolean {
      return this.getAttribute('contenteditable') === 'true';
    },
  });
  if (!('getBoundingClientRect' in Range.prototype)) {
    const zero = () =>
      ({ x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0, toJSON() {} }) as DOMRect;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (Range.prototype as any).getBoundingClientRect = zero;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (Range.prototype as any).getClientRects = () =>
      ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList;
  }
});

import { act, fireEvent, screen } from '@testing-library/react';
import { Editor as SlateEditor, Transforms } from 'slate';
import { ELEMENT_TO_NODE } from 'slate-dom';

import { canonicalize } from '@simlin/core/canonicalize';
import {
  isNamedViewElement,
  projectFromJson,
  type Model,
  type StockFlowView,
  type ViewElement,
} from '@simlin/core/datamodel';
import { Project as EngineProject, type JsonProject } from '@simlin/engine';

import type { EditorProps } from '../Editor';
import { describeWithEngine, loadEngine, mainModel } from './support/engine';
import { Person, type Place } from './support/person';

// A -> B by f, g from a cloud into A, h from B to a cloud, k between two clouds,
// x reads A and feeds f, an alias of A feeds k.

function baseModel() {
  return {
    name: 'main',
    stocks: [
      { name: 'A', initialEquation: '10', inflows: ['g'], outflows: ['f'] },
      { name: 'B', initialEquation: '0', inflows: ['f'], outflows: ['h'] },
    ],
    flows: [
      { name: 'g', equation: '1' },
      { name: 'f', equation: 'x' },
      { name: 'h', equation: 'B * 0.1' },
      { name: 'k', equation: '0' },
    ],
    auxiliaries: [{ name: 'x', equation: 'A * 0.1' }],
    views: [
      {
        elements: [
          { type: 'cloud', uid: 20, flowUid: 3, x: 0, y: 100 },
          {
            type: 'flow',
            uid: 3,
            name: 'g',
            x: 40,
            y: 100,
            points: [
              { x: 0, y: 100, attachedToUid: 20 },
              { x: 77.5, y: 100, attachedToUid: 1 },
            ],
          },
          { type: 'stock', uid: 1, name: 'A', x: 100, y: 100, labelSide: 'bottom' },
          {
            type: 'flow',
            uid: 4,
            name: 'f',
            x: 200,
            y: 100,
            points: [
              { x: 122.5, y: 100, attachedToUid: 1 },
              { x: 277.5, y: 100, attachedToUid: 2 },
            ],
          },
          { type: 'stock', uid: 2, name: 'B', x: 300, y: 100, labelSide: 'bottom' },
          {
            type: 'flow',
            uid: 5,
            name: 'h',
            x: 400,
            y: 100,
            points: [
              { x: 322.5, y: 100, attachedToUid: 2 },
              { x: 500, y: 100, attachedToUid: 21 },
            ],
          },
          { type: 'cloud', uid: 21, flowUid: 5, x: 500, y: 100 },
          { type: 'cloud', uid: 22, flowUid: 6, x: 0, y: 300 },
          {
            type: 'flow',
            uid: 6,
            name: 'k',
            x: 100,
            y: 300,
            points: [
              { x: 0, y: 300, attachedToUid: 22 },
              { x: 200, y: 300, attachedToUid: 23 },
            ],
          },
          { type: 'cloud', uid: 23, flowUid: 6, x: 200, y: 300 },
          { type: 'aux', uid: 7, name: 'x', x: 200, y: 20, labelSide: 'bottom' },
          { type: 'link', uid: 8, fromUid: 7, toUid: 4 },
          { type: 'link', uid: 9, fromUid: 1, toUid: 7 },
          { type: 'alias', uid: 10, aliasOfUid: 1, x: 100, y: 250 },
          { type: 'link', uid: 11, fromUid: 10, toUid: 6 },
        ],
        viewBox: { x: 0, y: 0, width: 1000, height: 1000 },
        zoom: 1,
      },
    ],
  };
}

const A: Place = { x: 100, y: 100 };
const B: Place = { x: 300, y: 100 };
const F: Place = { x: 200, y: 100 };
const H_END: Place = { x: 500, y: 100 };
const K: Place = { x: 100, y: 300 };
const K_END: Place = { x: 200, y: 300 };
const X: Place = { x: 200, y: 20 };

/** A person, with an engine that takes its time and can be made to fail. */
class Hurried {
  /** Project reads, as after an edit, that fail. */
  unread = 0;
  /** The next patch fails. */
  refuse = false;
  readonly patches: string[] = [];

  private constructor(readonly p: Person) {}

  static async open(model: object = baseModel(), over: Partial<EditorProps> = {}): Promise<Hurried> {
    rs.spyOn(console, 'error').mockImplementation(() => {});
    const project = { name: 'races', simSpecs: { startTime: 0, endTime: 3, dt: '1' }, models: [model] };
    const m = new Hurried(await Person.open(project as unknown as JsonProject, over));
    await m.p.controller.query(async (engine) => {
      const [apply, read] = [engine.applyPatch.bind(engine), engine.serializeJson.bind(engine)];
      engine.applyPatch = async (patch, options) => {
        await new Promise((resolve) => setTimeout(resolve, 30));
        if (m.refuse) {
          m.refuse = false;
          throw new Error('injected patch failure');
        }
        m.patches.push(...patch.models!.flatMap(({ ops }) => ops.map(({ type }) => type)));
        return apply(patch, options);
      };
      engine.serializeJson = async (format, includeStdlib) => {
        if (includeStdlib && m.unread > 0) {
          m.unread--;
          throw new Error('injected read failure');
        }
        return read(format, includeStdlib);
      };
    });
    return m;
  }

  /** Waits until all is done. */
  async done(): Promise<void> {
    await this.p.settled();
    await this.p.settled();
  }

  /** What the engine holds. */
  async engineModel(): Promise<Model> {
    const json = await this.p.controller.query((engine) => engine.serializeJson(undefined, true));
    return mainModel(projectFromJson(JSON.parse(json!) as JsonProject).models);
  }

  /** What the engine holds once all is done, which agrees with itself and with what is shown. */
  async agrees(): Promise<Model> {
    await this.done();
    const model = await this.engineModel();
    expect(disagreements(model)).toEqual([]);
    const shape = ({ elements }: StockFlowView): string[] =>
      elements
        .map((el) => (el.type === 'flow' ? `${el.uid} ${el.ident} ${ends(el).join('->')}` : `${el.uid} ${el.type}`))
        .sort();
    expect(shape(this.p.controller.getView()!)).toEqual(shape(model.views[0]));
    return model;
  }

  // --- the hands

  create(tool: 'Stock' | 'Variable', at: Place, name: string): void {
    this.p.tool(tool);
    this.p.click(at);
    this.p.name(name);
  }

  label(name: string): Place {
    const { x, y } = this.p.names().get(name)!;
    return { x: x + 2, y: y - 2 };
  }

  rename(from: string, to: string): void {
    this.p.doubleClick(this.label(from));
    this.p.name(to);
  }

  /** Drags the label of what is at a place to above it. */
  labelToTop(name: string, at: Place): void {
    this.p.drag(this.label(name), { x: at.x, y: at.y - 40 });
  }

  /** A press on the diagram that selects nothing else: it submits what is typed in the panel. */
  touchDiagram(): void {
    this.p.click({ x: 800, y: 700 }, { shift: true });
  }
}

type FlowElement = Extract<ViewElement, { type: 'flow' }>;
const ends = ({ points }: FlowElement): Array<number | undefined> => [
  points[0].attachedToUid,
  points[points.length - 1].attachedToUid,
];

/** Where a model and its diagram say different things: stocks list the flows at them, once, every variable is drawn, and nothing hangs in the air. */
function disagreements({ variables, views: [view] }: Model): string[] {
  const wrong: string[] = [];
  const byUid = new Map(view.elements.map((el) => [el.uid, el]));
  const drawn = new Set(view.elements.filter(isNamedViewElement).map(({ name }) => canonicalize(name)));
  const [into, outOf] = [new Map<number, string[]>(), new Map<number, string[]>()];
  const needs = (el: ViewElement, uid: number | undefined): void => {
    if (uid === undefined || !byUid.has(uid)) {
      wrong.push(`${el.type} ${el.uid} is at ${uid}, which is not there`);
    }
  };
  for (const el of view.elements) {
    if (el.type === 'flow') {
      const [from, to] = ends(el);
      [from, to].forEach((uid) => needs(el, uid));
      outOf.set(from!, [...(outOf.get(from!) ?? []), el.ident]);
      into.set(to!, [...(into.get(to!) ?? []), el.ident]);
    } else if (el.type === 'link') {
      [el.fromUid, el.toUid].forEach((uid) => needs(el, uid));
    } else if (el.type === 'alias') {
      needs(el, el.aliasOfUid);
    } else if (el.type === 'cloud') {
      needs(el, el.flowUid);
    }
    if (isNamedViewElement(el) && variables.get(canonicalize(el.name))?.type !== el.type) {
      wrong.push(`${el.name} is drawn as a ${el.type}`);
    }
  }
  for (const variable of variables.values()) {
    if (!drawn.has(variable.ident)) {
      wrong.push(`${variable.ident} is not drawn`);
    }
    if (variable.type === 'stock') {
      const { uid } = view.elements.find((el) => isNamedViewElement(el) && canonicalize(el.name) === variable.ident)!;
      for (const [says, is] of [
        [variable.inflows, into.get(uid) ?? []],
        [variable.outflows, outOf.get(uid) ?? []],
      ]) {
        const [a, b] = [says.map(canonicalize), is].map((names) => [...names].sort().join());
        if (a !== b) {
          wrong.push(`${variable.ident} lists ${a}, and ${b} are at it`);
        }
      }
    }
  }
  return wrong;
}

const inflows = (model: Model, ident: string): string[] => {
  const stock = model.variables.get(ident) as Extract<ReturnType<Model['variables']['get']>, { type: 'stock' }>;
  return stock.inflows.map(canonicalize).sort();
};
const units = (model: Model, ident: string): string | undefined => model.variables.get(ident)?.units;
const labelSide = (model: Model, uid: number): string | undefined =>
  (model.views[0].elements.find((el) => el.uid === uid) as { labelSide?: string }).labelSide;

/** The toasts the Editor shows. */
const alerts = (): string[] => [...document.querySelectorAll('[id="client-snackbar"]')].map((el) => el.textContent!);

const undoButton = (): HTMLButtonElement => screen.getByLabelText('Undo');

// --- the fields of the details panel

const UNITS = '.unitsEditor';
const NOTES = '.notesEditor';

const editorOf = (field: string): SlateEditor =>
  ELEMENT_TO_NODE.get(document.querySelector(field) as HTMLElement) as unknown as SlateEditor;
const text = (field: string): string => SlateEditor.string(editorOf(field), []);

async function type(field: string, more: string): Promise<void> {
  const editor = editorOf(field);
  await act(async () => {
    Transforms.insertText(editor, more, { at: SlateEditor.end(editor, []) });
    editor.onChange();
    await Promise.resolve();
  });
}

async function clear(field: string): Promise<void> {
  const editor = editorOf(field);
  await act(async () => {
    Transforms.delete(editor, { at: { anchor: SlateEditor.start(editor, []), focus: SlateEditor.end(editor, []) } });
    editor.onChange();
    await Promise.resolve();
  });
}

/** Holds back the opening of a project until what is returned is called. */
function holdOpening(): { readonly begun: () => boolean; readonly go: () => void } {
  let go!: () => void;
  let begun = false;
  const gate = new Promise<void>((resolve) => (go = resolve));
  const open = EngineProject.openProtobuf.bind(EngineProject);
  rs.spyOn(EngineProject, 'openProtobuf').mockImplementation(async (...args) => {
    begun = true;
    await gate;
    return open(...args);
  });
  return { begun: () => begun, go };
}

describeWithEngine('a person who does not wait for the engine', () => {
  beforeAll(async () => {
    await loadEngine();
  });
  afterEach(() => Person.leave());

  it('two flows let go on one stock, one after the other, both join it', async () => {
    const m = await Hurried.open();
    m.p.drag(H_END, A);
    m.p.drag(K_END, A);
    const model = await m.agrees();
    expect(inflows(model, 'a')).toEqual(['g', 'h', 'k']);
  });

  it('a variable made and a flow deleted: the one is there and the other gone', async () => {
    const m = await Hurried.open();
    m.create('Variable', { x: 600, y: 300 }, 'brand new');
    m.p.click(K);
    m.p.key('Delete');
    const model = await m.agrees();
    expect(model.variables.has('brand_new')).toBe(true);
    expect(model.variables.has('k')).toBe(false);
  });

  it('a flow let go on a stock, a label moved and another flow deleted: all is saved', async () => {
    const m = await Hurried.open();
    m.p.drag(H_END, A);
    m.labelToTop('x', X);
    m.p.click(K);
    m.p.key('Delete');
    const model = await m.agrees();
    expect(inflows(model, 'a')).toEqual(['g', 'h']);
    expect(labelSide(model, 7)).toBe('top');
    expect(model.variables.has('k')).toBe(false);
    const saved = mainModel(projectFromJson(m.p.saves[m.p.saves.length - 1]).models);
    expect(disagreements(saved)).toEqual([]);
    expect(inflows(saved, 'a')).toEqual(['g', 'h']);
  });

  it('Undo waits for a flow that is still joining, and then takes that back', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    expect(undoButton().disabled).toBe(false);
    m.p.drag(H_END, A);
    expect(undoButton().disabled).toBe(true);
    m.p.button('Undo');
    expect(inflows(await m.agrees(), 'a')).toEqual(['g', 'h']);
    m.p.button('Undo');
    const model = await m.agrees();
    expect(inflows(model, 'a')).toEqual(['g']);
    expect(labelSide(model, 7)).toBe('top');
  });

  it('a flow let go on a stock that lists it already is listed once', async () => {
    const listed = baseModel();
    listed.stocks[0].inflows = ['g', 'k'];
    const m = await Hurried.open(listed);
    m.p.drag(K_END, A);
    expect(inflows(await m.agrees(), 'a')).toEqual(['g', 'k']);
  });

  it('a flow drawn onto a stock that is still being made joins it', async () => {
    const m = await Hurried.open();
    m.create('Stock', { x: 600, y: 300 }, 'Reservoir');
    m.p.tool('Flow');
    m.p.drag(A, { x: 600, y: 300 });
    m.p.name('filling');
    expect(inflows(await m.agrees(), 'reservoir')).toEqual(['filling']);
  });

  it('the cloud of a flow that stays, alone in a selection box, is not deleted', async () => {
    const m = await Hurried.open();
    m.p.drag({ x: 180, y: 340 }, { x: 225, y: 280 });
    expect(m.p.selections).toEqual([[]]);
    m.p.key('Delete');
    const model = await m.agrees();
    expect(model.views[0].elements.some(({ uid }) => uid === 23)).toBe(true);
    expect(model.variables.has('k')).toBe(true);
  });

  it('what is typed in the panel lands before the drag that follows it, and stays in the panel', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.p.drag(A, { x: 150, y: 140 });
    const model = await m.agrees();
    expect(units(model, 'a')).toBe('widgets');
    expect(model.views[0].elements.find((el) => el.uid === 1)).toMatchObject({ x: 150, y: 140 });
    expect(m.patches).toEqual(['setUnits', 'editView']);
    expect(text(UNITS)).toBe('widgets');
  });

  it('a variable renamed again before it was renamed takes the second name, and so do the equations', async () => {
    const m = await Hurried.open();
    m.rename('x', 'Y');
    m.rename('Y', 'Z');
    const model = await m.agrees();
    expect([...model.variables.keys()].filter((ident) => ['x', 'y', 'z'].includes(ident))).toEqual(['z']);
    expect(model.variables.get('f')).toMatchObject({ equation: { equation: 'z' } });
    expect(alerts()).toEqual([]);
  });

  it('a variable renamed before it was made takes the new name', async () => {
    const m = await Hurried.open();
    m.create('Variable', { x: 600, y: 300 }, 'Births');
    m.rename('Births', 'Deaths');
    const model = await m.agrees();
    expect(model.variables.has('deaths')).toBe(true);
    expect(model.variables.has('births')).toBe(false);
    expect(alerts()).toEqual([]);
  });

  it('two names swapped by way of a third are swapped', async () => {
    const m = await Hurried.open();
    m.rename('x', 'tmp');
    m.rename('A', 'x');
    m.rename('tmp', 'A');
    const { variables } = await m.agrees();
    expect([variables.get('a')?.type, variables.get('x')?.type, alerts()]).toEqual(['aux', 'stock', []]);
  });

  it('what is typed in the panel of a variable whose rename is on its way lands on it', async () => {
    const m = await Hurried.open();
    m.rename('x', 'Y');
    m.p.click(X);
    await type(UNITS, 'widgets');
    m.touchDiagram();
    m.labelToTop('A', A);
    const model = await m.agrees();
    expect([units(model, 'y'), labelSide(model, 1), alerts()]).toEqual(['widgets', 'top', []]);
  });

  it('and also when that rename is refused', async () => {
    const m = await Hurried.open();
    m.refuse = true;
    m.rename('x', 'Y');
    m.p.click(X);
    await type(UNITS, 'widgets');
    m.touchDiagram();
    const model = await m.agrees();
    expect(model.variables.has('y')).toBe(false);
    expect(units(model, 'x')).toBe('widgets');
    expect(m.p.names().has('x')).toBe(true);
    expect(alerts()).toEqual(['injected patch failure']);
  });

  it('an edit that landed and could be read only the second time is kept, with what followed, and nothing is said', async () => {
    const m = await Hurried.open();
    m.unread = 1;
    m.create('Variable', { x: 600, y: 300 }, 'brand new');
    m.labelToTop('A', A);
    const model = await m.agrees();
    expect(model.variables.has('brand_new')).toBe(true);
    expect(labelSide(model, 1)).toBe('top');
    expect(alerts()).toEqual([]);
  });

  it('an edit that could not be read back is given up, with one made while the project is opened again', async () => {
    const m = await Hurried.open();
    const opening = holdOpening();
    m.unread = 2;
    m.create('Variable', { x: 600, y: 300 }, 'brand new');
    for (let i = 0; i < 400 && !opening.begun(); i++) {
      await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
    }
    expect(m.p.names().has('brand new')).toBe(true);
    m.labelToTop('A', A);
    opening.go();
    const model = await m.agrees();
    expect(model.variables.has('brand_new')).toBe(false);
    expect(labelSide(model, 1)).not.toBe('top');
    expect(m.p.names().has('brand new')).toBe(false);
    expect(alerts()).toEqual([
      'reading the project back after element creation failed: injected read failure (1 later edit discarded)',
    ]);
  });

  it('an engine that is gone for good is told of once, with a Reload, and nothing can be done or undone', async () => {
    const onReload = rs.fn();
    const m = await Hurried.open(baseModel(), { onReload });
    m.labelToTop('x', X);
    await m.done();
    expect(undoButton().disabled).toBe(false);
    rs.spyOn(EngineProject, 'openProtobuf').mockRejectedValue(new Error('reopen failed'));
    m.unread = 2;
    m.create('Variable', { x: 600, y: 300 }, 'brand new');
    await m.done();
    expect(screen.getAllByText('The model engine stopped working')).toHaveLength(1);
    m.labelToTop('A', A);
    await m.done();
    expect(alerts()).toEqual([]);
    expect(screen.getAllByText('The model engine stopped working')).toHaveLength(1);
    fireEvent.click(screen.getByText('Reload'));
    expect(onReload).toHaveBeenCalledTimes(1);
    expect(undoButton().disabled).toBe(true);
    m.p.controller.undoRedo('undo');
    expect(m.p.controller.getSnapshot().undoRedoQueued).toBe(false);
  });

  it('Delete right after the keys of an undo does nothing, and says nothing', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    m.p.click(K);
    m.p.key('z', { command: true });
    m.p.key('Delete');
    expect(m.p.selectedNames()).toEqual(['k']);
    const model = await m.agrees();
    expect(model.variables.has('k')).toBe(true);
    expect(labelSide(model, 7)).toBe('bottom');
    expect(alerts()).toEqual([]);
  });

  // --- a draft in the panel

  it('Undo takes back what is typed in the panel, and nothing else; Redo brings it back', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    m.p.click(A);
    await type(UNITS, 'widgets');
    // As a browser delivers it: React commits what the press changed before the
    // click, and a draft submitted by the press would disable the button.
    m.p.button('Undo');
    let model = await m.agrees();
    expect([units(model, 'a'), labelSide(model, 7), text(UNITS)]).toEqual(['', 'top', '']);
    m.p.button('Redo');
    model = await m.agrees();
    expect([units(model, 'a'), alerts()]).toEqual(['widgets', []]);
  });

  it('Undo with a draft that is refused keeps the draft, and undoes nothing', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.refuse = true;
    m.p.button('Undo');
    const model = await m.agrees();
    expect([labelSide(model, 7), units(model, 'a'), text(UNITS)]).toEqual(['top', '', 'widgets']);
    expect(alerts()).toEqual(['injected patch failure']);
  });

  it('Redo with a draft redoes, and then lands the draft', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    m.p.button('Undo');
    await m.done();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.p.button('Redo');
    const model = await m.agrees();
    expect([labelSide(model, 7), units(model, 'a'), text(UNITS), alerts()]).toEqual(['top', 'widgets', 'widgets', []]);
  });

  it('while an undo is under way the panel is read-only, and afterwards it is not', async () => {
    const m = await Hurried.open();
    m.labelToTop('x', X);
    await m.done();
    m.p.click(A);
    const editable = (): string | null => document.querySelector(UNITS)!.getAttribute('contenteditable');
    const opening = holdOpening();
    m.p.button('Undo');
    expect(editable()).toBe('false');
    opening.go();
    await m.done();
    expect(editable()).toBe('true');
  });

  it('what is typed on while what was typed is landing stays, and lands when it is submitted', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.touchDiagram();
    await type(UNITS, ' more');
    expect([units(await m.agrees(), 'a'), text(UNITS)]).toEqual(['widgets', 'widgets more']);
    m.touchDiagram();
    expect([units(await m.agrees(), 'a'), text(UNITS)]).toEqual(['widgets more', 'widgets more']);
  });

  it('a draft stays when a rename rewrites the equation beside it, and submitting it keeps the equation', async () => {
    const m = await Hurried.open();
    m.p.click(F);
    await type(UNITS, 'widgets');
    // By the engine, as from another view: the panel is on f all the while.
    const x = m.p.controller.getView()!.elements.find(({ uid }) => uid === 7)!;
    const upsert = [{ type: 'aux' as const, uid: 7, name: 'Y', x: x.x, y: x.y }];
    const ops = [{ type: 'editView' as const, payload: { index: 0, upsert, remove: [] } }];
    act(() => {
      void m.p.controller.enqueueEnginePatch({
        label: 'rename',
        modelName: 'main',
        patch: { models: [{ name: 'main', ops }] },
      });
    });
    await m.done();
    expect(text(UNITS)).toBe('widgets');
    m.touchDiagram();
    const model = await m.agrees();
    expect(model.variables.get('f')).toMatchObject({ units: 'widgets', equation: { equation: 'y' } });
    expect(alerts()).toEqual([]);
  });

  it('a draft whose edit is lost with the engine stays, to be submitted again', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.unread = 2;
    m.touchDiagram();
    expect([units(await m.agrees(), 'a'), text(UNITS)]).toEqual(['', 'widgets']);
    expect(alerts()).toEqual(['reading the project back after equation update failed: injected read failure']);
    m.touchDiagram();
    expect(units(await m.agrees(), 'a')).toBe('widgets');
  });

  for (const [field, of] of [
    [UNITS, (model: Model) => units(model, 'a')],
    [NOTES, (model: Model) => model.variables.get('a')?.documentation],
  ] as const) {
    it(`${field}: what was typed and submitted, and is cleared while it lands, is cleared by the next press`, async () => {
      const m = await Hurried.open();
      m.p.click(A);
      await type(field, 'widgets');
      m.touchDiagram();
      await clear(field);
      expect([of(await m.agrees()), text(field)]).toEqual(['widgets', '']);
      m.touchDiagram();
      expect([of(await m.agrees()), text(field), alerts()]).toEqual(['', '', []]);
    });
  }

  it('a field cleared after it landed, while another holds a draft, is submitted with it', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.touchDiagram();
    await type(NOTES, 'hello');
    await m.done();
    await clear(UNITS);
    m.touchDiagram();
    const model = await m.agrees();
    expect([units(model, 'a'), model.variables.get('a')?.documentation, text(UNITS)]).toEqual(['', 'hello', '']);
  });

  it('another variable that is clicked while the panel holds a draft has a panel of its own', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.p.click(B);
    expect(text(UNITS)).toBe('');
    m.touchDiagram();
    const model = await m.agrees();
    expect([units(model, 'a'), units(model, 'b')]).toEqual(['widgets', '']);
  });

  it('a panel opened again while its own text is landing shows that text, which is no draft', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.p.click(B);
    m.p.click(A);
    expect(text(UNITS)).toBe('widgets');
    expect([units(await m.agrees(), 'a'), text(UNITS), alerts()]).toEqual(['widgets', 'widgets', []]);
    const patches = m.patches.length;
    m.touchDiagram();
    await m.done();
    expect(m.patches).toHaveLength(patches);
  });

  it('and when that text is refused, it is a draft to submit again', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    await type(UNITS, 'widgets');
    m.refuse = true;
    m.p.click(B);
    m.p.click(A);
    expect([units(await m.agrees(), 'a'), text(UNITS)]).toEqual(['', 'widgets']);
    expect(alerts()).toEqual(['injected patch failure']);
    m.touchDiagram();
    expect(units(await m.agrees(), 'a')).toBe('widgets');
  });

  it('a label side that a file does not give is not given by a pan or an edit of something else', async () => {
    const plain = baseModel();
    delete (plain.views[0].elements.find(({ uid }) => uid === 7) as { labelSide?: string }).labelSide;
    const m = await Hurried.open(plain);
    const stored = async (uid: number): Promise<unknown> =>
      ((await m.p.element(uid)) as { labelSide?: string }).labelSide;
    m.p.drag({ x: 800, y: 700 }, { x: 820, y: 700 }, { shift: true });
    m.p.drag({ x: 820, y: 700 }, { x: 800, y: 700 }, { shift: true });
    await m.done();
    expect(await stored(7)).toBeUndefined();
    m.labelToTop('A', A);
    await m.done();
    expect([await stored(7), await stored(1)]).toEqual([undefined, 'top']);
  });

  it('a flow being drawn closes the panel, which stays closed until the flow has its name', async () => {
    const m = await Hurried.open();
    m.p.click(A);
    expect(document.querySelector(UNITS)).not.toBeNull();
    m.p.tool('Flow');
    m.p.drag({ x: 600, y: 500 }, { x: 720, y: 500 });
    expect(document.querySelector(UNITS)).toBeNull();
    m.p.name('leak');
    expect((await m.agrees()).variables.get('leak')?.type).toBe('flow');
  });
});
