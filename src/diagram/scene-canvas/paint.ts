// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Paints a diagram on an HTML canvas from the engine's display list. What to
// draw where is the scene's (docs/design/diagram-scene.md); this gives each
// paint its colours and widths, and adds what only the web app knows: results,
// warnings, the selection and the drop target.

import type { Series } from '@simlin/core/common';
import type { SceneElement, SceneLabel, ScenePaint, SceneShape } from '@simlin/engine/scene';

import { Dark2 } from '../colors';
import type { Picture } from './picture';
import { sparkline, type SparklineGeometry } from './sparkline';
import { LABEL_FONTS, type DiagramTheme } from './theme';

/** Where the canvas looks: the offset in the model's units, and the zoom. */
export interface View {
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
}

export interface Size {
  readonly width: number;
  readonly height: number;
}

/** What the drawing shows beside the diagram itself. */
export interface Marks {
  readonly selection: ReadonlySet<number>;
  readonly target: { readonly uid: number; readonly valid: boolean } | null;
  /** The box being drawn around what to select, in the model's coordinates. */
  readonly box: { readonly x: number; readonly y: number; readonly width: number; readonly height: number } | undefined;
  /** The element whose label is under its editor. */
  readonly naming: number | undefined;
  readonly series: (ident: string) => readonly Series[] | undefined;
  readonly hasWarning: (element: SceneElement) => boolean;
}

interface Style {
  readonly fill?: keyof DiagramTheme;
  readonly fillAlpha?: number;
  readonly stroke: keyof DiagramTheme;
  readonly width: number;
  readonly dash?: readonly number[];
}

const outlined: Style = { fill: 'white', stroke: 'black', width: 1 };
const STYLES: Readonly<Record<ScenePaint, Style>> = {
  stock: outlined,
  aux: outlined,
  module: outlined,
  valve: outlined,
  alias: { ...outlined, dash: [2, 2] },
  flowPipeOuter: { stroke: 'black', width: 4 },
  flowPipeInner: { stroke: 'white', width: 2 },
  arrowheadFlow: outlined,
  // The outline is scaled to 27/55 of its drawing, and its stroke of 2 with it.
  cloud: { fill: 'white', stroke: 'cloud', width: (2 * 27) / 55 },
  connector: { stroke: 'connector', width: 0.5 },
  connectorDashed: { stroke: 'connector', width: 0.5, dash: [2, 2] },
  arrowheadLink: { fill: 'connector', stroke: 'connector', width: 1 },
  group: { fill: 'field', fillAlpha: 0.5, stroke: 'textLight', width: 1 },
};

function selectedStyle(paint: ScenePaint): Style {
  const style = STYLES[paint];
  switch (paint) {
    case 'cloud':
    case 'flowPipeInner':
      return style;
    case 'connector':
    case 'connectorDashed':
      return { stroke: 'selected', width: 1 };
    case 'arrowheadLink':
      return { ...style, fill: 'selected', stroke: 'selected' };
    case 'group':
      return { ...style, stroke: 'selected', width: 2 };
    default:
      return { ...style, stroke: 'selected' };
  }
}

const SELECTED = Object.fromEntries(
  Object.keys(STYLES).map((paint) => [paint, selectedStyle(paint as ScenePaint)]),
) as Readonly<Record<ScenePaint, Style>>;

// The shapes that say whether a drop on them is allowed.
const TARGETS: ReadonlySet<ScenePaint> = new Set(['stock', 'aux', 'alias', 'valve', 'module']);

// A label's halo is its letters grown by 4 and blurred by 2 at 85%, which these
// strokes of falling width, laid over each other, come close to.
const HALO: ReadonlyArray<readonly [width: number, alpha: number]> = [
  [13, 0.1],
  [10, 0.19],
  [7, 0.33],
  [4, 0.49],
];
/** How far a halo reaches past an element's bounds. */
const HALO_REACH = 8;

const ALIGN = { start: 'left', middle: 'center', end: 'right' } as const;
export const WARNING_RADIUS = 3;
const NO_DASH: number[] = [];

const paths = new WeakMap<SceneShape, Path2D>();

function pathOf(shape: SceneShape): Path2D {
  let path = paths.get(shape);
  if (path === undefined) {
    path = new Path2D();
    if (shape.type === 'rect') {
      if (shape.cornerRadius > 0) {
        path.roundRect(shape.x, shape.y, shape.width, shape.height, shape.cornerRadius);
      } else {
        path.rect(shape.x, shape.y, shape.width, shape.height);
      }
    } else if (shape.type === 'circle') {
      path.arc(shape.cx, shape.cy, shape.r, 0, 2 * Math.PI);
    } else {
      const { d } = shape;
      for (let i = 0; i < d.length; ) {
        switch (d[i++]) {
          case 0:
            path.moveTo(d[i++], d[i++]);
            break;
          case 1:
            path.lineTo(d[i++], d[i++]);
            break;
          case 2:
            path.bezierCurveTo(d[i++], d[i++], d[i++], d[i++], d[i++], d[i++]);
            break;
          default:
            path.closePath();
        }
      }
    }
    paths.set(shape, path);
  }
  return path;
}

interface SparklinePaths {
  readonly width: number;
  readonly height: number;
  readonly geometry: SparklineGeometry | undefined;
  readonly lines: readonly Path2D[];
}

// By a variable's results, which keep their identity while they are the same.
const sparklines = new WeakMap<readonly Series[], SparklinePaths[]>();

function sparklineOf(series: readonly Series[], width: number, height: number): SparklinePaths {
  let known = sparklines.get(series);
  if (known === undefined) {
    known = [];
    sparklines.set(series, known);
  }
  let found = known.find((s) => s.width === width && s.height === height);
  if (found === undefined) {
    const geometry = sparkline(series, width, height);
    const lines = (geometry?.lines ?? []).map((points) => {
      const path = new Path2D();
      for (let i = 0; i < points.length; i += 2) {
        path.lineTo(points[i], points[i + 1]);
      }
      return path;
    });
    found = { width, height, geometry, lines };
    known.push(found);
  }
  return found;
}

/**
 * Gives a canvas a size on the page, and a pixel for each of the screen's there,
 * so that nothing it is painted with is stretched, or as many more as are asked
 * for. Returns how many pixels there are for each of the page's.
 */
export function fitToScreen(surface: HTMLCanvasElement, size: Size, atLeast = 1): number {
  const ratio = Math.max(window.devicePixelRatio || 1, atLeast);
  const [width, height] = [Math.round(size.width * ratio), Math.round(size.height * ratio)];
  if (surface.width !== width || surface.height !== height) {
    surface.width = width;
    surface.height = height;
  }
  surface.style.width = `${width / ratio}px`;
  surface.style.height = `${height / ratio}px`;
  return ratio;
}

/** Paints what is in sight of a diagram. `ratio` is the screen's pixels for each of the page's. */
export function paint(
  ctx: CanvasRenderingContext2D,
  picture: Picture,
  theme: DiagramTheme,
  view: View,
  size: Size,
  ratio: number,
  marks: Marks,
): void {
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, size.width * ratio, size.height * ratio);
  const scale = view.zoom * ratio;
  ctx.setTransform(scale, 0, 0, scale, view.x * scale, view.y * scale);
  ctx.lineJoin = 'round';
  ctx.miterLimit = 4;

  const left = -view.x - HALO_REACH;
  const top = -view.y - HALO_REACH;
  const right = size.width / view.zoom - view.x + HALO_REACH;
  const bottom = size.height / view.zoom - view.y + HALO_REACH;
  const target = marks.target === null ? undefined : picture.get(marks.target.uid);
  for (const element of picture.elements()) {
    const { bounds } = element;
    if (bounds.right < left || bounds.left > right || bounds.bottom < top || bounds.top > bottom) {
      continue;
    }
    // A target is marked wherever its variable is drawn.
    const isTarget =
      target !== undefined && (element === target || (element.kind === 'alias' && element.ident === target.ident));
    paintElement(ctx, theme, element, marks, isTarget ? (marks.target!.valid ? 'targetGood' : 'targetBad') : undefined);
  }

  if (marks.box !== undefined) {
    const { x, y, width, height } = marks.box;
    ctx.globalAlpha = 0.2;
    ctx.fillStyle = theme.selectionBox;
    ctx.fillRect(x, y, width, height);
    ctx.strokeStyle = theme.selected;
    ctx.lineWidth = 1;
    ctx.strokeRect(x, y, width, height);
    ctx.globalAlpha = 1;
  }
}

function paintElement(
  ctx: CanvasRenderingContext2D,
  theme: DiagramTheme,
  element: SceneElement,
  marks: Marks,
  drop: 'targetGood' | 'targetBad' | undefined,
): void {
  const selected = drop === undefined && marks.selection.has(element.uid);
  const styles = selected ? SELECTED : STYLES;
  for (const shape of element.shapes) {
    const style = styles[shape.paint];
    const path = pathOf(shape);
    if (style.fill !== undefined) {
      ctx.globalAlpha = style.fillAlpha ?? 1;
      ctx.fillStyle = theme[style.fill];
      ctx.fill(path);
      ctx.globalAlpha = 1;
    }
    const marked = drop !== undefined && TARGETS.has(shape.paint);
    ctx.strokeStyle = theme[marked ? drop : style.stroke];
    ctx.lineWidth = marked ? 2 : style.width;
    ctx.setLineDash(style.dash === undefined ? NO_DASH : [...style.dash]);
    ctx.stroke(path);
  }
  ctx.setLineDash(NO_DASH);
  paintSparkline(ctx, theme, element, marks);
  if (marks.hasWarning(element)) {
    paintWarning(ctx, theme, element);
  }
  if (element.label !== null && element.uid !== marks.naming) {
    paintLabel(ctx, theme, element.label, selected);
  }
}

/** Where the results of what an element shows are drawn, and their lines there; undefined where there are none. */
export function resultsIn(
  { sparkline: slot, ident }: SceneElement,
  marks: Pick<Marks, 'series'>,
): (SparklineGeometry & { x: number; y: number; width: number; paths: readonly Path2D[] }) | undefined {
  const series = slot === null || ident === null ? undefined : marks.series(ident);
  if (slot === null || series === undefined || series.length === 0) {
    return undefined;
  }
  const { geometry, lines } = sparklineOf(series, slot.width, slot.height);
  return geometry && { x: slot.x, y: slot.y, width: slot.width, ...geometry, paths: lines };
}

/** The colour of one of so many lines of results. */
export const lineColour = (i: number, count: number): string => (count === 1 ? '#2299dd' : Dark2[i % Dark2.length]);

function paintSparkline(ctx: CanvasRenderingContext2D, theme: DiagramTheme, element: SceneElement, marks: Marks): void {
  const results = resultsIn(element, marks);
  if (results === undefined) {
    return;
  }
  const { x, y, width, axis, paths: lines } = results;
  ctx.save();
  ctx.translate(x, y);
  ctx.lineCap = 'round';
  ctx.strokeStyle = theme.textLight;
  ctx.lineWidth = 0.75;
  ctx.beginPath();
  ctx.moveTo(0, axis);
  ctx.lineTo(width, axis);
  ctx.stroke();
  ctx.lineWidth = 0.5;
  lines.forEach((line, i) => {
    ctx.strokeStyle = lineColour(i, lines.length);
    ctx.stroke(line);
  });
  ctx.restore();
}

/** Where a warning's dot goes: the upper right of the shape a variable is drawn as. */
export function warningAt(element: SceneElement): { x: number; y: number } | undefined {
  const drawn = element.shapes.filter((shape) => TARGETS.has(shape.paint));
  // Of an arrayed variable's three copies, the one where the variable is.
  const shape = drawn[drawn.length === 3 ? 1 : 0];
  switch (shape?.type) {
    case 'rect':
      return { x: shape.x + shape.width - 1, y: shape.y + 1 };
    case 'circle':
      return { x: shape.cx + shape.r * Math.SQRT1_2, y: shape.cy - shape.r * Math.SQRT1_2 };
    default:
      return undefined;
  }
}

function paintWarning(ctx: CanvasRenderingContext2D, theme: DiagramTheme, element: SceneElement): void {
  const at = warningAt(element);
  if (at !== undefined) {
    ctx.fillStyle = theme.warning;
    ctx.beginPath();
    ctx.arc(at.x, at.y, WARNING_RADIUS, 0, 2 * Math.PI);
    ctx.fill();
  }
}

function paintLabel(ctx: CanvasRenderingContext2D, theme: DiagramTheme, label: SceneLabel, selected: boolean): void {
  // Spaces at the ends and in a row show as SVG shows them.
  const lines = label.lines.map(({ text, x, y }) => ({ text: text.trim().replace(/\s+/g, ' '), x, y }));
  ctx.font = `${label.fontWeight} ${label.fontSize}px ${LABEL_FONTS}`;
  ctx.textAlign = ALIGN[label.anchor];
  ctx.textBaseline = label.baseline;
  if (label.halo) {
    ctx.strokeStyle = theme.white;
    for (const [width, alpha] of HALO) {
      ctx.lineWidth = width;
      ctx.globalAlpha = alpha;
      for (const { text, x, y } of lines) {
        ctx.strokeText(text, x, y);
      }
    }
    ctx.globalAlpha = 1;
  }
  ctx.fillStyle = theme[selected ? 'selected' : label.paint === 'label' ? 'black' : 'textMuted'];
  for (const { text, x, y } of lines) {
    ctx.fillText(text, x, y);
  }
}
