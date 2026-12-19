// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What the painter puts on the canvas for a real scene, read from the calls it
 * makes: the colour and width of each paint, plain, selected and as a drop
 * target, held to the stylesheets of the SVG canvas; results, warnings, the
 * name under its editor; and that what is out of sight is left out. How it
 * looks is held to the SVG canvas pixel by pixel in the app's browser tests.
 */

import { describe, it, expect, beforeAll, afterAll, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import type { Series } from '@simlin/core/common';
import { Project } from '@simlin/engine';
import { DiagramDocument } from '@simlin/engine/diagram-document';
import type { Scene, SceneElement, ScenePaint } from '@simlin/engine/scene';

import { paint, type Marks } from '../scene-canvas/paint';
import { Picture } from '../scene-canvas/picture';
import type { DiagramTheme } from '../scene-canvas/theme';
import { loadEngine } from './support/engine';

class FakePath {
  readonly calls: Array<[string, ...number[]]> = [];
  constructor() {
    return new Proxy(this, {
      get: (target, name: string) =>
        name === 'calls' ? target.calls : (...args: number[]) => void target.calls.push([name, ...args]),
    });
  }
}

interface Mark {
  readonly op: 'fill' | 'stroke' | 'fillText' | 'strokeText' | 'fillRect' | 'strokeRect';
  readonly args: readonly unknown[];
  readonly style: string;
  readonly width: number;
  readonly alpha: number;
  readonly dash: readonly number[];
}

/** A 2D context that writes down what is put on it and with what. */
function recorder(): { ctx: CanvasRenderingContext2D; marks: Mark[] } {
  const marks: Mark[] = [];
  let dash: readonly number[] = [];
  let state: Record<string, unknown> = { globalAlpha: 1, lineWidth: 1 };
  const saved: Array<Record<string, unknown>> = [];
  const ctx = new Proxy(
    {},
    {
      set: (_target, name: string, value) => {
        state[name] = value;
        return true;
      },
      get:
        (_target, name: string) =>
        (...args: unknown[]) => {
          if (name === 'setLineDash') {
            dash = args[0] as number[];
          } else if (name === 'save') {
            saved.push({ ...state });
          } else if (name === 'restore') {
            state = saved.pop()!;
          } else if (/^(fill|stroke)/.test(name)) {
            marks.push({
              op: name as Mark['op'],
              args,
              style: String(state[name.startsWith('fill') ? 'fillStyle' : 'strokeStyle']),
              width: state.lineWidth as number,
              alpha: state.globalAlpha as number,
              dash,
            });
          }
        },
    },
  ) as CanvasRenderingContext2D;
  return { ctx, marks };
}

// Each colour is its own name, so a mark says which it was painted with.
const theme = Object.fromEntries(
  [
    'black',
    'white',
    'cloud',
    'connector',
    'field',
    'textLight',
    'textMuted',
    'selected',
    'targetGood',
    'targetBad',
    'warning',
    'selectionBox',
    'font',
  ].map((name) => [name, name]),
) as unknown as DiagramTheme;

const plain: Marks = {
  selection: new Set(),
  target: null,
  box: undefined,
  naming: undefined,
  series: () => undefined,
  hasWarning: () => false,
};
const everything = { width: 1e6, height: 1e6 };
const view = { x: 1e5, y: 1e5, zoom: 1 };

function painted(elements: readonly SceneElement[], marks: Partial<Marks> = {}, at = view, size = everything): Mark[] {
  const picture = new Picture();
  picture.replace({ version: 1, modelName: 'main', contentBounds: null, elements });
  const { ctx, marks: made } = recorder();
  paint(ctx, picture, theme, at, size, 1, { ...plain, ...marks });
  return made;
}

describe('paint', () => {
  let fishbanks: Scene;
  let arrays: Scene;
  let aliased: Scene;

  beforeAll(async () => {
    rs.stubGlobal('Path2D', FakePath);
    await loadEngine();
    const scene = async (file: string): Promise<Scene> => {
      const project = await Project.open(fs.readFileSync(path.join(__dirname, '..', '..', '..', file)));
      const document = DiagramDocument.open(await project.serializeProtobuf());
      await project.dispose();
      const drawn = document.scene('main');
      document.dispose();
      return drawn;
    };
    fishbanks = await scene('default_projects/fishbanks/model.xmile');
    arrays = await scene('test/arrays1/arrays.stmx');
    aliased = await scene('test/alias1/alias1.stmx');
  });
  afterAll(() => {
    rs.unstubAllGlobals();
  });

  const named = (ident: string): SceneElement =>
    fishbanks.elements.find((el) => el.ident === ident && el.kind !== 'alias')!;
  const first = (kind: SceneElement['kind']): SceneElement => fishbanks.elements.find((el) => el.kind === kind)!;

  /** An element of one shape, so its marks are that paint's. */
  const only = (shapePaint: ScenePaint): SceneElement => ({
    uid: 1,
    kind: 'aux',
    layer: 1,
    ident: null,
    isArrayed: false,
    bounds: { left: 0, top: 0, right: 9, bottom: 9 },
    shapes: [{ type: 'circle', cx: 5, cy: 5, r: 4, paint: shapePaint }],
    sparkline: null,
    label: null,
  });
  const styleOf = (marks: Mark[]): { fill?: string; stroke?: string; width?: number; dash?: readonly number[] } => {
    const stroke = marks.find(({ op }) => op === 'stroke');
    const fill = marks.find(({ op }) => op === 'fill');
    return { fill: fill?.style, stroke: stroke?.style, width: stroke?.width, dash: stroke?.dash };
  };

  // A row for every paint of the contract, as the SVG canvas's stylesheets have
  // them (`drawing/*.module.css`): plain, selected, and as a drop target, where
  // undefined is a shape that does not say whether a drop is allowed.
  const [outline, dashed] = [{ fill: 'white', dash: [] }, [2, 2]];
  const rows: Record<ScenePaint, readonly [object, object, boolean]> = {
    stock: [{ ...outline, stroke: 'black', width: 1 }, { ...outline, stroke: 'selected', width: 1 }, true],
    aux: [{ ...outline, stroke: 'black', width: 1 }, { ...outline, stroke: 'selected', width: 1 }, true],
    module: [{ ...outline, stroke: 'black', width: 1 }, { ...outline, stroke: 'selected', width: 1 }, true],
    valve: [{ ...outline, stroke: 'black', width: 1 }, { ...outline, stroke: 'selected', width: 1 }, true],
    alias: [
      { fill: 'white', stroke: 'black', width: 1, dash: dashed },
      { fill: 'white', stroke: 'selected', width: 1, dash: dashed },
      true,
    ],
    flowPipeOuter: [
      { fill: undefined, stroke: 'black', width: 4, dash: [] },
      { fill: undefined, stroke: 'selected', width: 4, dash: [] },
      false,
    ],
    flowPipeInner: [
      { fill: undefined, stroke: 'white', width: 2, dash: [] },
      { fill: undefined, stroke: 'white', width: 2, dash: [] },
      false,
    ],
    arrowheadFlow: [{ ...outline, stroke: 'black', width: 1 }, { ...outline, stroke: 'selected', width: 1 }, false],
    cloud: [{ ...outline, stroke: 'cloud', width: 54 / 55 }, { ...outline, stroke: 'cloud', width: 54 / 55 }, false],
    connector: [
      { fill: undefined, stroke: 'connector', width: 0.5, dash: [] },
      { fill: undefined, stroke: 'selected', width: 1, dash: [] },
      false,
    ],
    connectorDashed: [
      { fill: undefined, stroke: 'connector', width: 0.5, dash: dashed },
      { fill: undefined, stroke: 'selected', width: 1, dash: [] },
      false,
    ],
    arrowheadLink: [
      { fill: 'connector', stroke: 'connector', width: 1, dash: [] },
      { fill: 'selected', stroke: 'selected', width: 1, dash: [] },
      false,
    ],
    group: [
      { fill: 'field', stroke: 'textLight', width: 1, dash: [] },
      { fill: 'field', stroke: 'selected', width: 2, dash: [] },
      false,
    ],
  };
  for (const [name, [asIs, selected, isTarget]] of Object.entries(rows)) {
    it(`paints ${name}`, () => {
      const element = only(name as ScenePaint);
      expect(styleOf(painted([element]))).toEqual(asIs);
      expect(styleOf(painted([element], { selection: new Set([1]) }))).toEqual(selected);
      for (const valid of [true, false]) {
        const drop = styleOf(painted([element], { target: { uid: 1, valid } }));
        const colour = valid ? 'targetGood' : 'targetBad';
        expect(drop).toEqual(isTarget ? { ...asIs, stroke: colour, width: 2 } : asIs);
      }
    });
  }

  it('marks a drop target wherever its variable is drawn, and nothing else', () => {
    const alias = aliased.elements.find((el) => el.kind === 'alias')!;
    const target = aliased.elements.find((el) => el.ident === alias.ident && el !== alias)!;
    const bad = painted(aliased.elements, { target: { uid: target.uid, valid: false } }).filter(
      ({ style }) => style === 'targetBad',
    );
    expect(bad).toHaveLength(aliased.elements.filter((el) => el.ident === target.ident).length);
    expect(bad.length).toBeGreaterThan(1);
  });

  it('writes a name on its halo, in the colour of the selection when selected, and not under its editor', () => {
    const stock = named('fish_stock');
    const text = (marks: Mark[]): Mark[] => marks.filter(({ op }) => op === 'fillText' || op === 'strokeText');
    const asIs = text(painted([stock]));
    expect(asIs.map(({ op }) => op)).toEqual(['strokeText', 'strokeText', 'strokeText', 'strokeText', 'fillText']);
    expect(asIs.map(({ style }) => style)).toEqual(['white', 'white', 'white', 'white', 'black']);
    expect(asIs[4].args).toEqual(['Fish stock', stock.label!.lines[0].x, stock.label!.lines[0].y]);
    expect(asIs[4].alpha).toBe(1);
    expect(text(painted([stock], { selection: new Set([stock.uid]) }))[4].style).toBe('selected');
    expect(text(painted([stock], { naming: stock.uid }))).toEqual([]);
  });

  const time = Float64Array.from({ length: 10 }, (_, i) => i);
  const line = (name: string): Series => ({ name, time, values: time });

  it('draws results in every shape with a slot for them, an arrayed one a line for each element', () => {
    const asked: string[] = [];
    const lines = (elements: readonly SceneElement[], count: number): Mark[] => {
      const all = Array.from({ length: count }, (_, i) => line(`${i}`));
      const series = (ident: string): Series[] => {
        asked.push(ident);
        return all;
      };
      return painted(elements, { series }).filter(
        ({ op, width }) => op === 'stroke' && (width === 0.75 || width === 0.5),
      );
    };
    for (const kind of ['stock', 'flow', 'aux', 'alias'] as const) {
      const element = [...fishbanks.elements, ...aliased.elements].find((el) => el.kind === kind)!;
      expect(lines([element], 1).map(({ style, width }) => [style, width])).toEqual([
        ['textLight', 0.75],
        ['#2299dd', 0.5],
      ]);
      expect(asked.pop()).toBe(element.ident);
    }
    const arrayed = arrays.elements.find((el) => el.isArrayed)!;
    const drawnLines = lines([arrayed], 3).map(({ style }) => style);
    expect(drawnLines).toHaveLength(4);
    expect(new Set(drawnLines.slice(1)).size).toBe(3);
    // Nothing to draw where there are no results.
    const ops = (marks: Mark[]): string[] => marks.map(({ op, style, width }) => `${op} ${style} ${width}`);
    for (const none of [undefined, []]) {
      expect(ops(painted([first('stock')], { series: () => none }))).toEqual(ops(painted([first('stock')])));
    }
  });

  it('puts a dot at the upper right of a variable with something wrong', () => {
    const dot = (element: SceneElement): Mark[] =>
      painted([element], { hasWarning: (el) => el === element }).filter(({ style }) => style === 'warning');
    const arrayed = arrays.elements.find((el) => el.isArrayed)!;
    const module: SceneElement = {
      ...only('module'),
      kind: 'module',
      shapes: [{ type: 'rect', x: 0, y: 0, width: 55, height: 45, cornerRadius: 5, paint: 'module' }],
    };
    for (const element of [first('stock'), first('flow'), first('aux'), arrayed, module]) {
      expect(dot(element).map(({ op }) => op)).toEqual(['fill']);
    }
    expect(dot(first('link'))).toEqual([]);
    expect(painted([first('stock')]).some(({ style }) => style === 'warning')).toBe(false);
  });

  it('draws the box around what is being selected', () => {
    const box = { x: 1, y: 2, width: 30, height: 40 };
    expect(painted([], { box }).map(({ op, args, style, alpha }) => [op, args, style, alpha])).toEqual([
      ['fillRect', [1, 2, 30, 40], 'selectionBox', 0.2],
      ['strokeRect', [1, 2, 30, 40], 'selected', 0.2],
    ]);
  });

  it('leaves out what is out of sight, on every side, and at every zoom', () => {
    const { bounds } = named('fish_stock');
    const size = { width: 100, height: 80 };
    for (const zoom of [0.2, 1, 5]) {
      const seen = (left: number, top: number): boolean =>
        painted([named('fish_stock')], {}, { x: -left, y: -top, zoom }, size).length > 0;
      const [w, h] = [size.width / zoom, size.height / zoom];
      expect(seen(bounds.left, bounds.top)).toBe(true);
      // Its halo reaches past its bounds, so it is painted when they only touch.
      expect(seen(bounds.right + 1, bounds.top)).toBe(true);
      expect(seen(bounds.right + 20, bounds.top)).toBe(false);
      expect(seen(bounds.left - w - 20, bounds.top)).toBe(false);
      expect(seen(bounds.left, bounds.bottom + 20)).toBe(false);
      expect(seen(bounds.left, bounds.top - h - 20)).toBe(false);
    }
  });
});
