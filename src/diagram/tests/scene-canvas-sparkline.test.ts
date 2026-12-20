// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect } from '@rstest/core';

import type { Series } from '@simlin/core/common';

import { sparkline, type Polyline } from '../scene-canvas/sparkline';

const times = (n: number, step = 1): Float64Array => Float64Array.from({ length: n }, (_, i) => 1900 + i * step);
const series = (time: Float64Array, value: (i: number) => number): Series => ({
  name: 'v',
  time,
  values: Float64Array.from(time, (_, i) => value(i)),
});
const pairs = (line: Polyline): Array<[number, number]> =>
  Array.from({ length: line.length / 2 }, (_, i) => [line[2 * i], line[2 * i + 1]]);

describe('sparkline', () => {
  // By hand, from the rules of docs/design/diagram-scene.md.
  for (const [what, values, height, axis, lines] of [
    ['a rising line', [[0, 1, 2, 3]], 6, 6, [[6, 4, 2, 0]]],
    ['a line that never reaches 0, which is in its slot all the same', [[2, 4, 3, 2]], 8, 8, [[4, 0, 2, 4]]],
    ['a line below 0', [[-3, -1, -2, 0]], 6, 0, [[6, 2, 4, 0]]],
    ['a line that is below 0 throughout', [[-3, -1, -2, -3]], 6, 0, [[6, 2, 4, 6]]],
    ['a line at 0', [[0, 0, 0, 0]], 6, 6, [[6, 6, 6, 6]]],
    [
      'a line for each element, on one scale',
      [
        [0, 1, 2, 2],
        [0, -2, -4, 0],
      ],
      6,
      2,
      [
        [2, 1, 0, 0],
        [2, 4, 6, 2],
      ],
    ],
  ] as const) {
    it(`draws ${what}`, () => {
      const drawn = sparkline(
        values.map((own) => series(times(4), (i) => own[i])),
        9,
        height,
      )!;
      expect(drawn.axis).toBe(axis);
      expect(drawn.lines.map(pairs)).toEqual(lines.map((ys) => ys.map((y, i) => [3 * i, y])));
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
    const [low, high] = [Math.min(...many.values), Math.max(...many.values)];
    const every = [...many.values].map((v, i): [number, number] => [
      (43 * i) / (many.values.length - 1),
      (33 * (high - v)) / (high - low),
    ]);
    const reach = (points: ReadonlyArray<[number, number]>): Map<number, [number, number]> => {
      const columns = new Map<number, [number, number]>();
      for (const [x, y] of points) {
        const column = Math.min(171, Math.floor(x * 4));
        const [low, high] = columns.get(column) ?? [Infinity, -Infinity];
        columns.set(column, [Math.min(low, y), Math.max(high, y)]);
      }
      return columns;
    };
    const wanted = reach(every);
    for (const [column, [low, high]] of reach(drawn)) {
      expect(low).toBeCloseTo(wanted.get(column)![0], 6);
      expect(high).toBeCloseTo(wanted.get(column)![1], 6);
    }
    expect(Math.min(...drawn.map(([, y]) => y))).toBeCloseTo(0, 6);
    expect(drawn[0][0]).toBe(0);
    expect(drawn[drawn.length - 1][0]).toBeCloseTo(43, 6);
    // In order, so it is one line.
    expect(drawn.every(([x], i) => i === 0 || x >= drawn[i - 1][0])).toBe(true);
  });
});
