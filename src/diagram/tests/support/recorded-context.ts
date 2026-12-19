// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** Stands in for a 2D canvas, which jsdom has none of: it writes down what is painted, and with what. */

export interface Mark {
  readonly op: 'fill' | 'stroke' | 'fillText' | 'strokeText' | 'fillRect' | 'strokeRect';
  readonly args: readonly unknown[];
  readonly style: string;
  readonly width: number;
  readonly alpha: number;
  readonly dash: readonly number[];
  readonly font: string;
}

/** A `Path2D` that is a list of calls. */
export class RecordedPath {
  readonly calls: Array<[string, ...number[]]> = [];
  constructor() {
    return new Proxy(this, {
      get: (target, name: string) =>
        name === 'calls' ? target.calls : (...args: number[]) => void target.calls.push([name, ...args]),
    });
  }
}

export interface RecordedContext {
  readonly ctx: CanvasRenderingContext2D;
  /** What was put on the canvas since it was last cleared. */
  readonly marks: () => readonly Mark[];
  /** Where the origin was put, and the scale. */
  readonly transform: () => { readonly scale: number; readonly x: number; readonly y: number };
  /** How often it was cleared, which is how often it was painted. */
  readonly times: () => number;
}

export function recordedContext(): RecordedContext {
  let marks: Mark[] = [];
  let times = 0;
  let transform = { scale: 1, x: 0, y: 0 };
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
          if (name === 'clearRect') {
            marks = [];
            times++;
          } else if (name === 'setTransform') {
            const [scale, , , , x, y] = args as number[];
            transform = { scale, x, y };
          } else if (name === 'setLineDash') {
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
              font: String(state.font ?? ''),
            });
          }
        },
    },
  ) as CanvasRenderingContext2D;
  return { ctx, marks: () => marks, transform: () => transform, times: () => times };
}
