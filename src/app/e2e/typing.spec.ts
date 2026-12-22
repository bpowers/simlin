// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A person clicks into a field and types at once. The page draws slowly, as it
 * does with a large model or on a slow machine: whatever a field leaves for the
 * next frame comes after the keys, every time and not now and then.
 */

import { expect, test, type Page } from '@playwright/test';

import type { JsonModel } from '@simlin/engine';

import { Site } from './site';

const viewBox = { x: 0, y: 0, width: 1280, height: 900 };
const model = {
  auxiliaries: [{ name: 'one', equation: '14', units: 'people', documentation: 'a note' }],
  views: [{ viewBox, elements: [{ type: 'aux', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' }] }],
} as unknown as Partial<JsonModel>;

let site: Site;
test.beforeAll(async () => {
  site = await Site.start();
});
test.afterAll(async () => {
  await site.stop();
});

type SlowWindow = Window & { frameDelay?: number };

/** Opens the panel of the one variable, and then has each frame come `delay` ms late. */
async function openPanel(page: Page, name: string, delay = 200): Promise<void> {
  await page.addInitScript(() => {
    const request = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (run) => {
      const late = (window as SlowWindow).frameDelay;
      return request(late === undefined ? run : () => void setTimeout(() => run(window.performance.now()), late));
    };
  });
  await site.keep(name, model);
  await site.open(page, name);
  await page.mouse.click(400, 300);
  await expect(page.getByText('people')).toBeVisible();
  // What the panel asks the engine for has come, and is drawn.
  await expect(page.locator('.katex')).toBeVisible();
  await page.evaluate((late) => void ((window as SlowWindow).frameDelay = late), delay);
}

/** The place in a text on the page after so many of its letters. */
async function after(page: Page, text: string, letters: number): Promise<{ x: number; y: number }> {
  return page
    .getByText(text, { exact: true })
    .last()
    .evaluate((element, at) => {
      const range = document.createRange();
      const node = document.createTreeWalker(element, NodeFilter.SHOW_TEXT).nextNode()!;
      range.setStart(node, at - 1);
      range.setEnd(node, at);
      const { right, top, height } = range.getBoundingClientRect();
      return { x: right - 1, y: top + height / 2 };
    }, letters);
}

/** What the field that has the keyboard shows, once every late frame has come. */
async function shown(page: Page): Promise<string> {
  await page.waitForTimeout(500);
  return page.evaluate(() => document.activeElement!.textContent!.replace('\uFEFF', ''));
}

for (const [field, text, saved] of [
  ['equation', '14', 'equation'],
  ['units', 'people', 'units'],
  ['notes', 'a note', 'documentation'],
] as const) {
  test(`${field}: what is typed right after the click replaces what is selected`, async ({ page }) => {
    await openPanel(page, field);
    const end = await after(page, text, text.length);
    await page.mouse.click(end.x, end.y);
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.type('2');
    // A late frame comes here, when there is no letter any more where the click was.
    await page.waitForTimeout(400);
    await page.keyboard.type('17');
    expect(await shown(page)).toBe('217');
    // And it is what the model gets.
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect.poll(async () => (await site.saved(field)).auxiliaries[0][saved]).toBe('217');
  });

  test(`${field}: what is typed right after the click is where the click was`, async ({ page }) => {
    await openPanel(page, field);
    const at = await after(page, text, 1);
    await page.mouse.click(at.x, at.y);
    await page.keyboard.type('217');
    expect(await shown(page)).toBe(`${text[0]}217${text.slice(1)}`);
  });
}

test('name: what is typed right after the double click replaces the name', async ({ page }) => {
  await openPanel(page, 'name');
  await page.mouse.dblclick(400, 322);
  await page.keyboard.type('other');
  await page.keyboard.press('Enter');
  await expect.poll(async () => (await site.saved('name')).auxiliaries[0].name).toBe('other');
});
