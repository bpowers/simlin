// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A diagram edited by hand in a notebook cell, where one engine does what two
 * do in the app: it draws and edits the diagram, and opens and runs the model.
 * What reaches the kernel is what was seen. What a person can do on a diagram,
 * thing by thing, is in src/diagram/tests/diagram-behaviours.test.tsx, and in
 * the app's journeys (src/app/e2e).
 */

import { test, expect, type Page } from '@playwright/test';

import type { JsonProject } from '@simlin/engine';

import { canvasOf, drawnIn, settledStock } from './drawn';
import { mountWidget, serveHarness, widgetState, type HarnessWindow } from './support';

const project = {
  name: 'by hand',
  simSpecs: { startTime: 0, endTime: 10, dt: '1' },
  models: [
    {
      name: 'main',
      stocks: [{ name: 'A', initialEquation: '10', inflows: [], outflows: ['f'] }],
      flows: [{ name: 'f', equation: '1' }],
      auxiliaries: [],
      views: [
        {
          elements: [
            { type: 'stock', uid: 1, name: 'A', x: 300, y: 200 },
            {
              type: 'flow',
              uid: 2,
              name: 'f',
              x: 400,
              y: 200,
              points: [
                { x: 322.5, y: 200, attachedToUid: 1 },
                { x: 500, y: 200, attachedToUid: 3 },
              ],
            },
            { type: 'cloud', uid: 3, flowUid: 2, x: 500, y: 200 },
          ],
        },
      ],
    },
  ],
} as unknown as JsonProject;

/** The projects that reached the kernel. */
const saved = (page: Page): Promise<JsonProject[]> =>
  page.evaluate(() =>
    (window as unknown as HarnessWindow).harness.models[0].snapshots.map(({ json }) => JSON.parse(json) as never),
  );
const last = async (page: Page): Promise<JsonProject['models'][0]> => {
  const all = await saved(page);
  return all[all.length - 1].models[0];
};

test('a stock is dragged, a flow drawn and named, and both are undone and redone, in the cell and in the kernel', async ({
  page,
}) => {
  const errors: string[] = [];
  page.on('pageerror', (err) => errors.push(err.message));
  await serveHarness(page);
  await mountWidget(page, 'cell1', widgetState(JSON.stringify(project)));
  const cell = page.locator('#cell1');
  await expect(canvasOf(cell)).toBeVisible({ timeout: 60_000 });
  const stock = await settledStock(canvasOf(cell));
  const box = (await canvasOf(cell).boundingBox())!;
  const at = (x: number, y: number): [number, number] => [box.x + stock.x + x - 300, box.y + stock.y + y - 200];

  // Given up in the middle, it is where it was, and nothing is saved.
  await page.mouse.move(...at(300, 200));
  await page.mouse.down();
  await page.mouse.move(...at(300, 260), { steps: 5 });
  await page.keyboard.press('Escape');
  await page.mouse.up();
  await page.mouse.click(...at(200, 320));
  expect(await settledStock(canvasOf(cell))).toEqual(stock);
  expect(await saved(page)).toEqual([]);

  await page.mouse.move(...at(300, 200));
  await page.mouse.down();
  await page.mouse.move(...at(300, 280), { steps: 5 });
  await page.mouse.up();
  await expect.poll(() => saved(page)).toHaveLength(1);
  const elements = (await last(page)).views![0].elements as Array<{ x: number; y: number; points: object[] }>;
  expect(elements[0]).toMatchObject({ x: 300, y: 280 });
  // The flow bends to its stock, and its cloud stays.
  expect(elements[1].points.length).toBeGreaterThan(2);
  expect(elements[2]).toMatchObject({ x: 500, y: 200 });

  await cell.getByRole('button', { name: 'hide or show editor tools' }).click();
  await cell.getByRole('button', { name: 'Flow', exact: true }).click();
  await page.mouse.move(...at(300, 280));
  await page.mouse.down();
  await page.mouse.move(...at(420, 280), { steps: 5 });
  await page.mouse.up();
  await expect(cell.getByRole('textbox', { name: 'Name', exact: true })).toHaveValue('New Flow');
  await page.keyboard.type('leak');
  await page.keyboard.press('Enter');
  const outflows = async (): Promise<string[] | undefined> => (await last(page)).stocks[0].outflows;
  await expect.poll(outflows).toEqual(['f', 'leak']);
  await expect(drawnIn(cell).filter({ hasText: 'leak, flow' })).toHaveCount(1);

  await cell.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(outflows).toEqual(['f']);
  await expect(drawnIn(cell).filter({ hasText: 'leak, flow' })).toHaveCount(0);
  await cell.getByRole('button', { name: 'Redo' }).click();
  await expect.poll(outflows).toEqual(['f', 'leak']);
  await expect(drawnIn(cell).filter({ hasText: 'leak, flow' })).toHaveCount(1);
  expect(errors).toEqual([]);
});
