// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A variable's equation as the details panel draws it: KaTeX's stylesheet and
 * ours together lay it out, so only a browser can say where a line ends.
 */

import { expect, test } from '@playwright/test';

import type { JsonModel } from '@simlin/engine';

import { Site } from './site';

let site: Site;
test.beforeAll(async () => {
  site = await Site.start();
});
test.afterAll(async () => {
  await site.stop();
});

test('a long equation goes on in the next line', async ({ page }) => {
  const long = Array.from({ length: 12 }, () => 'rate * share').join(' + ');
  await site.keep('long', {
    auxiliaries: [
      { name: 'long', equation: long },
      { name: 'rate', equation: '4' },
      { name: 'share', equation: '2' },
    ],
    views: [
      {
        viewBox: { x: 0, y: 0, width: 1280, height: 900 },
        elements: [{ type: 'aux', uid: 1, name: 'long', x: 200, y: 300, labelSide: 'bottom' }],
      },
    ],
  } as unknown as Partial<JsonModel>);
  await site.open(page, 'long');
  await page.mouse.click(200, 300);
  const equation = page.locator('.katex-display');
  await expect(equation).toBeVisible();
  await page.evaluate(() => document.fonts.ready);

  const [end, room] = await equation.evaluate((el) => [
    Math.max(...[...el.querySelectorAll('[data-eqnloc]')].map((part) => part.getBoundingClientRect().right)),
    el.getBoundingClientRect().right,
  ]);
  expect(end).toBeLessThanOrEqual(room);
});
