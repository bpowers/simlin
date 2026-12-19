// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect } from '@rstest/core';

import * as React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

import type { Series } from '@simlin/core/common';

import { Sparkline } from '../drawing/Sparkline';
import { sparkline, type Polyline } from '../scene-canvas/sparkline';

const times = (n: number, step = 1): Float64Array => Float64Array.from({ length: n }, (_, i) => 1900 + i * step);
const series = (time: Float64Array, value: (i: number) => number): Series => ({
  name: 'v',
  time,
  values: Float64Array.from(time, (_, i) => value(i)),
});
const pairs = (line: Polyline): Array<[number, number]> =>
  Array.from({ length: line.length / 2 }, (_, i) => [line[2 * i], line[2 * i + 1]]);

/** The lines the SVG canvas draws, its axis first. */
function drawnBySvg(all: readonly Series[], width: number, height: number): Array<Array<[number, number]>> {
  const markup = renderToStaticMarkup(React.createElement(Sparkline, { series: [...all], width, height }));
  return [...markup.matchAll(/ d="([^"]*)"/g)].map(([, d]) =>
    d
      .split(/[ML]/)
      .filter((point) => point !== '')
      .map((point) => point.split(',').map(Number) as [number, number]),
  );
}

describe('sparkline', () => {
  const time = times(40, 0.5);
  for (const [what, all] of [
    ['a rising line', [series(time, (i) => i)]],
    ['a line below 0', [series(time, (i) => -3 - Math.sin(i))]],
    ['a line far below 0', [series(time, (i) => -240 + i / 40)]],
    ['a line at 0', [series(time, () => 0)]],
    ['a line for each element, on one scale', [series(time, (i) => i), series(time, (i) => -2 * i)]],
  ] as const) {
    it(`draws ${what} where the SVG canvas does`, () => {
      const drawn = sparkline(all, 43, 33)!;
      const [axis, ...lines] = drawnBySvg(all, 43, 33);
      expect(axis[0][1]).toBeCloseTo(drawn.axis, 4);
      // The scale holds 0, so its line is in the slot, whatever the values are.
      expect(drawn.axis).toBeGreaterThanOrEqual(0);
      expect(drawn.axis).toBeLessThanOrEqual(33);
      expect(drawn.lines).toHaveLength(lines.length);
      drawn.lines.forEach((line, l) => {
        expect(line.length / 2).toBe(lines[l].length);
        pairs(line).forEach(([x, y], i) => {
          expect(x).toBeCloseTo(lines[l][i][0], 4);
          expect(y).toBeCloseTo(lines[l][i][1], 4);
        });
      });
    });
  }

  it('leaves out what is not a number, and keeps the rest on its scale', () => {
    const drawn = sparkline([series(times(5), (i) => [1, NaN, 2, Infinity, 4][i])], 4, 4)!;
    expect(pairs(drawn.lines[0])).toEqual([
      [0, 3],
      [2, 2],
      [4, 0],
    ]);
  });

  it('draws nothing without results, a span of time, or a number', () => {
    expect(sparkline([], 7, 7)).toBeUndefined();
    expect(sparkline([series(times(1), () => 1)], 7, 7)).toBeUndefined();
    expect(sparkline([series(times(9, 0), () => 1)], 7, 7)).toBeUndefined();
    expect(sparkline([series(times(9), () => NaN)], 7, 7)).toBeUndefined();
  });

  it('draws many saved times with few points that reach as far, column by column', () => {
    const many = series(times(40_000, 0.01), (i) => Math.sin(i / 900) * i + (i === 12_345 ? 90_000 : 0));
    const drawn = pairs(sparkline([many], 43, 33)!.lines[0]);
    expect(drawn.length).toBeLessThan(43 * 4 * 4 + 1);
    const every = drawnBySvg([many], 43, 33)[1];
    const reach = (points: ReadonlyArray<[number, number]>): Map<number, [number, number]> => {
      const columns = new Map<number, [number, number]>();
      for (const [x, y] of points) {
        const column = Math.min(171, Math.floor(x * 4));
        const [low, high] = columns.get(column) ?? [Infinity, -Infinity];
        columns.set(column, [Math.min(low, y), Math.max(high, y)]);
      }
      return columns;
    };
    // The SVG's numbers are rounded, which can put a point in the next column.
    const wanted = reach(every);
    for (const [column, [low, high]] of reach(drawn)) {
      expect(low).toBeCloseTo(wanted.get(column)![0], 0);
      expect(high).toBeCloseTo(wanted.get(column)![1], 0);
    }
    expect(Math.min(...drawn.map(([, y]) => y))).toBeCloseTo(0, 6);
    expect(drawn[0][0]).toBe(0);
    expect(drawn[drawn.length - 1][0]).toBeCloseTo(43, 6);
    // In order, so it is one line.
    expect(drawn.every(([x], i) => i === 0 || x >= drawn[i - 1][0])).toBe(true);
  });
});
