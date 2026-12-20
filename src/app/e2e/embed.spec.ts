// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** A diagram embedded in someone's page by the `sd-model` element: a still picture, as wide as its place and as high as that makes it. */

import { expect, test, type Page } from '@playwright/test';

import { Site } from './site';

let site: Site;
test.beforeAll(async () => {
  site = await Site.start('build-component');
  await site.keepFile('fishbanks', 'default_projects/fishbanks/model.xmile');
});
test.afterAll(async () => {
  await site.stop();
});

/** Opens a page with the diagram in a place, and lets nothing go out to anywhere else. */
async function embed(page: Page, place: string): Promise<void> {
  const body = `<!doctype html><meta charset="utf-8"><body style="margin: 0"><div id="place" style="${place}">
    <sd-model username="me" projectName="fishbanks"></sd-model></div><script src="/static/js/sd-component.js"></script>`;
  await page.route('**', (route) => {
    const url = route.request().url();
    return url === `${site.url}/host.html`
      ? route.fulfill({ contentType: 'text/html', body })
      : url.startsWith(site.url)
        ? route.continue()
        : route.abort();
  });
  // The element keeps its shadow root to itself.
  await page.addInitScript(() => {
    const attach = Element.prototype.attachShadow;
    Element.prototype.attachShadow = function (this: Element) {
      return attach.call(this, { mode: 'open' });
    };
  });
  await page.goto(`${site.url}/host.html`);
  await expect(page.getByRole('list', { name: 'In this diagram' }).getByText('Fish stock, stock')).toHaveCount(1);
}

test('is drawn as wide as its place, follows it, and leaves the page its scrolling', async ({ page }) => {
  await embed(page, 'width: 700px');
  const canvas = page.locator('canvas');
  const box = async () => (await canvas.boundingBox())!;
  await expect.poll(async () => (await box()).width).toBeCloseTo(700, 0);
  const wide = await box();
  expect(wide.height).toBeGreaterThan(300);
  expect(wide.height).toBeLessThan(450);
  // Painted, with the blue lines of a run.
  await expect
    .poll(() =>
      canvas.evaluate((el: HTMLCanvasElement) => {
        const { data } = el.getContext('2d')!.getImageData(0, 0, el.width, el.height);
        let blue = 0;
        for (let i = 0; i < data.length; i += 4) {
          blue += data[i + 3] > 0 && data[i + 2] - data[i] > 60 ? 1 : 0;
        }
        return blue;
      }),
    )
    .toBeGreaterThan(200);
  await page.evaluate(() => {
    document.getElementById('place')!.style.width = '350px';
  });
  await expect.poll(async () => (await box()).width).toBeCloseTo(350, 0);
  expect(Math.abs((await box()).height - wide.height / 2)).toBeLessThan(1);
  expect(await canvas.evaluate((el) => window.getComputedStyle(el.parentElement!).touchAction)).toBe('auto');
});
