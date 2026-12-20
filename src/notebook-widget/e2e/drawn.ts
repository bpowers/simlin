// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What a notebook journey can see of a painted diagram: the names in it, from
 * the list it keeps for screen readers, and where its stock is, from the
 * picture itself. src/pysimlin/e2e uses it too.
 */

import { expect, type Locator } from '@playwright/test';

export interface Place {
  readonly x: number;
  readonly y: number;
}

/** The canvas the diagram in an Editor is painted on. */
export const canvasOf = (editor: Locator): Locator => editor.locator('.simlin-canvas canvas');

/** The elements in the diagram, each as "name, kind". */
export const drawnIn = (editor: Locator): Locator =>
  editor.getByRole('list', { name: 'In this diagram' }).getByRole('listitem');

/**
 * Where the middle of the diagram's only stock is, from the canvas's corner: a
 * box 45 by 35 with a dark outline, as it is drawn unselected, at a zoom of 1
 * and in the light theme.
 */
async function stockIn(canvas: Locator): Promise<Place | null> {
  return canvas.evaluate((el: HTMLCanvasElement) => {
    const { width, height } = el;
    const { data } = el.getContext('2d')!.getImageData(0, 0, width, height);
    const dark = (x: number, y: number): boolean => {
      const i = 4 * (y * width + x);
      return data[i + 3] > 100 && data[i] < 170 && data[i + 1] < 170 && data[i + 2] < 170;
    };
    const edges: Array<{ x: number; y: number }> = [];
    for (let y = 0; y < height; y++) {
      for (let x = 0, from = 0; x <= width; x++) {
        if (x === width || !dark(x, y)) {
          if (x - from >= 44 && x - from <= 47) {
            edges.push({ x: (from + x) / 2, y: y + 0.5 });
          }
          from = x + 1;
        }
      }
    }
    for (const top of edges) {
      const bottom = edges.find(({ x, y }) => Math.abs(x - top.x) <= 1 && y - top.y >= 34 && y - top.y <= 36);
      if (bottom !== undefined) {
        return { x: top.x, y: (top.y + bottom.y) / 2 };
      }
    }
    return null;
  });
}

/** Where the stock is once it is drawn and has stopped moving, as after a pan that runs on. */
export async function settledStock(canvas: Locator): Promise<Place> {
  let at: Place | null = null;
  await expect
    .poll(
      async () => {
        const before = at;
        at = await stockIn(canvas);
        return at !== null && before !== null && at.x === before.x && at.y === before.y;
      },
      { timeout: 10_000, intervals: [250], message: 'waiting for the stock to stand still' },
    )
    .toBe(true);
  return at!;
}
