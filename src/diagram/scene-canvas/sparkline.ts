// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core

import type { Series } from '@simlin/core/common';

/** A line of a sparkline: x and y in turn. */
export type Polyline = Float64Array;

export interface SparklineGeometry {
  /** Where 0 is. */
  readonly axis: number;
  readonly lines: readonly Polyline[];
}

// How finely a line is drawn, in points for each unit of the diagram. More saved
// times than that fall on one place, and only their lowest and highest show: a
// variable is 7 or 43 units wide, and a run can save thousands of times. The
// diagram is drawn at up to 5 times its size.
const PointsPerUnit = 4;

/**
 * The lines that results draw in a slot `width` by `height`, by the rules of
 * `docs/design/diagram-scene.md`: all on one scale, which holds 0, over the
 * first series' times. Values that are not numbers are left out. Undefined when
 * there is nothing to draw.
 */
export function sparkline(series: readonly Series[], width: number, height: number): SparklineGeometry | undefined {
  const time = series[0]?.time;
  if (time === undefined || time.length < 2) {
    return undefined;
  }
  const xMin = time[0];
  const xSpan = time[time.length - 1] - xMin;
  let yMin = 0;
  let yMax = -Infinity;
  for (const { values } of series) {
    for (const v of values) {
      if (Number.isFinite(v)) {
        yMin = Math.min(yMin, v);
        yMax = Math.max(yMax, v);
      }
    }
  }
  if (!(xSpan > 0) || yMax === -Infinity) {
    return undefined;
  }
  const ySpan = Math.max(0, yMax) - yMin || 1;
  const x = (t: number): number => (width * (t - xMin)) / xSpan;
  const y = (v: number): number => height - (height * (v - yMin)) / ySpan;
  const columns = Math.ceil(width * PointsPerUnit);
  return { axis: y(0), lines: series.map(({ values }) => polyline(time, values, x, y, columns, width)) };
}

function polyline(
  time: Readonly<Float64Array>,
  values: Readonly<Float64Array>,
  x: (t: number) => number,
  y: (v: number) => number,
  columns: number,
  width: number,
): Polyline {
  const points: number[] = [];
  const n = Math.min(time.length, values.length);
  if (n <= 2 * columns) {
    for (let i = 0; i < n; i++) {
      if (Number.isFinite(values[i])) {
        points.push(x(time[i]), y(values[i]));
      }
    }
    return Float64Array.from(points);
  }
  // The values of one column, from its first to its last: that and its extremes,
  // in the order they come, draw what all of them would.
  let from = 0;
  while (from < n) {
    const column = Math.min(columns - 1, Math.floor((x(time[from]) / width) * columns));
    let to = from + 1;
    while (to < n && Math.min(columns - 1, Math.floor((x(time[to]) / width) * columns)) === column) {
      to++;
    }
    let low = -1;
    let high = -1;
    let first = -1;
    let last = -1;
    for (let i = from; i < to; i++) {
      const v = values[i];
      if (!Number.isFinite(v)) {
        continue;
      }
      first = first === -1 ? i : first;
      last = i;
      low = low === -1 || v < values[low] ? i : low;
      high = high === -1 || v > values[high] ? i : high;
    }
    for (const i of [...new Set([first, low, high, last])].filter((i) => i !== -1).sort((a, b) => a - b)) {
      points.push(x(time[i]), y(values[i]));
    }
    from = to;
  }
  return Float64Array.from(points);
}
