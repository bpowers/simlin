// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import type { JsonProject } from '@simlin/engine';

import type { Place, Spot } from './person';

export const aux = (uid: number, name: string, x: number, y: number, labelSide = 'right'): object => ({
  type: 'aux',
  uid,
  name,
  x,
  y,
  labelSide,
});
export const stock = (uid: number, name: string, x: number, y: number): object => ({
  type: 'stock',
  uid,
  name,
  x,
  y,
  labelSide: 'bottom',
});

// A -> B through f; a cloud -> C through h; x is linked to f; y has an alias; m
// is a module of its own model.
export const PROJECT = {
  name: 'behaviours',
  simSpecs: { startTime: 0, endTime: 5, dt: '1' },
  models: [
    {
      name: 'main',
      stocks: [
        { name: 'A', initialEquation: '10', inflows: [], outflows: ['f'] },
        { name: 'B', initialEquation: '0', inflows: ['f'], outflows: [] },
        { name: 'C', initialEquation: '0', inflows: ['h'], outflows: [] },
      ],
      flows: [
        { name: 'f', equation: 'x' },
        { name: 'h', equation: '1' },
      ],
      auxiliaries: [
        { name: 'x', equation: '0.1' },
        { name: 'y', equation: '2' },
        { name: 'z', equation: 'no such thing' },
      ],
      modules: [{ name: 'm', modelName: 'child' }],
      views: [
        {
          viewBox: { x: 0, y: 0, width: 1000, height: 1000 },
          elements: [
            stock(1, 'A', 100, 100),
            stock(2, 'B', 300, 100),
            stock(3, 'C', 300, 300),
            {
              type: 'flow',
              uid: 4,
              name: 'f',
              x: 200,
              y: 100,
              labelSide: 'top',
              points: [
                { x: 122.5, y: 100, attachedToUid: 1 },
                { x: 277.5, y: 100, attachedToUid: 2 },
              ],
            },
            {
              type: 'flow',
              uid: 5,
              name: 'h',
              x: 210,
              y: 300,
              labelSide: 'top',
              points: [
                { x: 140, y: 300, attachedToUid: 21 },
                { x: 277.5, y: 300, attachedToUid: 3 },
              ],
            },
            { type: 'cloud', uid: 21, flowUid: 5, x: 140, y: 300 },
            aux(7, 'x', 200, 200),
            { type: 'link', uid: 8, fromUid: 7, toUid: 4 },
            aux(9, 'y', 450, 200),
            aux(10, 'z', 450, 300),
            { type: 'module', uid: 11, name: 'm', x: 600, y: 100, labelSide: 'bottom' },
            { type: 'alias', uid: 12, aliasOfUid: 9, x: 600, y: 300, labelSide: 'right' },
          ],
        },
      ],
    },
    {
      name: 'child',
      stocks: [],
      flows: [],
      auxiliaries: [{ name: 'inner', equation: '1' }],
      views: [{ viewBox: { x: 0, y: 0, width: 1000, height: 1000 }, elements: [aux(1, 'inner', 100, 100)] }],
    },
  ],
} as unknown as JsonProject;

export const A: Spot = { on: 'A', x: 100, y: 100 };
export const B: Spot = { on: 'B', x: 300, y: 100 };
export const C: Spot = { on: 'C', x: 300, y: 300 };
export const X: Spot = { on: 'x', x: 200, y: 200 };
export const Y: Spot = { on: 'y', x: 450, y: 200 };
export const M: Spot = { on: 'm', x: 600, y: 100 };
export const ALIAS: Spot = { on: 12, x: 600, y: 300 };
export const CLOUD: Spot = { on: 21, x: 140, y: 300 };
export const VALVE: Spot = { on: 'f', x: 200, y: 100 };
export const PIPE: Spot = { on: 'f', part: 'pipe', x: 240, y: 100 };
export const F_END: Spot = { on: 'f', part: 'arrowhead', x: 274, y: 100 };
export const LINK: Spot = { on: 8, part: 'pipe', x: 200, y: 160 };
export const NOTHING: Spot = { x: 800, y: 700 };
export const by = (p: Place, x: number, y: number): Place => ({ x: p.x + x, y: p.y + y });
