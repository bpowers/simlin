// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** Diagrams embedded in someone's page by the `sd-model` element: still pictures, each as wide as its place and as high as that makes it. */

import { expect, test, type Locator, type Page } from '@playwright/test';

import { rectanglesOn } from './pdf';
import { Site } from './site';

let site: Site;
test.beforeAll(async () => {
  site = await Site.start('build-component');
  await site.keepFile('fishbanks', 'default_projects/fishbanks/model.xmile');
  await site.keepFile('population', 'default_projects/population/model.xmile');
  await site.keep('empty', { views: [{ elements: [] }] });
});
test.afterAll(async () => {
  await site.stop();
});

/** Opens a page with diagrams, each in a place like this, and lets nothing go out to anywhere else. */
async function embed(page: Page, place: string, projects = ['fishbanks']): Promise<void> {
  const places = projects.map(
    (name) => `<div class="place" style="${place}"><sd-model username="me" projectName="${name}"></sd-model></div>`,
  );
  const body = `<!doctype html><meta charset="utf-8"><body style="margin: 0">${places.join('')}
    <script src="/static/js/sd-component.js"></script>`;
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
  await expect(
    page
      .getByRole('list', { name: 'In this diagram' })
      .getByText(/, stock$/)
      .first(),
  ).toBeAttached();
}

/** How many points are of the blue that results are drawn in, thin as they are; a cloud's has less green in it. */
const results = (canvas: Locator): Promise<number> =>
  canvas.evaluate((el: HTMLCanvasElement) => {
    const { data } = el.getContext('2d')!.getImageData(0, 0, el.width, el.height);
    let blue = 0;
    for (let i = 0; i < data.length; i += 4) {
      const [red, green, blues] = data.subarray(i, i + 3);
      blue += data[i + 3] > 0 && blues - red > 40 && 2 * (green - red) > blues - red ? 1 : 0;
    }
    return blue;
  });

test('is drawn as wide as its place, follows it, and leaves the page its scrolling', async ({ page }) => {
  await embed(page, 'width: 700px');
  const canvas = page.locator('canvas');
  const box = async () => (await canvas.boundingBox())!;
  await expect.poll(async () => (await box()).width).toBeCloseTo(700, 0);
  const wide = await box();
  expect(wide.height).toBeGreaterThan(300);
  expect(wide.height).toBeLessThan(450);
  await expect.poll(() => results(canvas)).toBeGreaterThan(50);
  // As sharp as the screen is: a pixel for each of its own.
  const sharp = async (): Promise<void> => {
    const { width } = await box();
    const pixels = await canvas.evaluate((el: HTMLCanvasElement) => el.width / window.devicePixelRatio);
    expect(Math.abs(pixels - width)).toBeLessThan(1);
  };
  await sharp();
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('.place')!.style.width = '350px';
  });
  await expect.poll(async () => (await box()).width).toBeCloseTo(350, 0);
  expect(Math.abs((await box()).height - wide.height / 2)).toBeLessThan(1);
  await sharp();
  expect(await canvas.evaluate((el) => window.getComputedStyle(el.parentElement!).touchAction)).toBe('auto');
});

test('goes on paper whole, as wide as there is room', async ({ page, browserName }) => {
  test.skip(browserName !== 'chromium', 'only Chromium prints for a test');
  await embed(page, 'width: 100%');
  const canvas = page.locator('canvas');
  await expect.poll(() => results(canvas)).toBeGreaterThan(50);
  const across = await canvas.evaluate((el) => parseFloat(el.parentElement!.style.aspectRatio));
  // Letter, upright, is 612 points wide, and the window is wider. Stocks are 45 by 35, as nothing else is.
  const pdf = await page.pdf({ format: 'Letter' });
  const stocks = rectanglesOn(pdf).filter(({ sides }) => Math.abs(sides - 45 / 35) < 0.001);
  expect(stocks.length).toBeGreaterThan(2);
  for (const { width, height } of stocks) {
    expect(width).toBeCloseTo((45 * 612) / across, 0);
    expect(width / height).toBeCloseTo(45 / 35, 2);
  }
  // On the screen it is as it was.
  await expect.poll(async () => (await canvas.boundingBox())!.width).toBeCloseTo(1280, 0);
});

test('takes up what it always has: the page is laid out around it', async ({ page }) => {
  await embed(page, 'width: 700px', ['fishbanks', 'empty']);
  const heights = (): Promise<number[]> =>
    page.locator('sd-model').evaluateAll((all) => all.map((el) => el.getBoundingClientRect().height));
  const { height: drawn } = (await page.locator('canvas').first().boundingBox())!;
  // Each stands on a line of text of its own, with the room under it that the line has.
  const [full, empty] = await heights();
  expect(full - drawn).toBeGreaterThan(4);
  expect(full - drawn).toBeLessThan(8);
  // Nothing drawn is as high as a browser makes a picture without a size.
  expect(Math.abs(empty - 150 - (full - drawn))).toBeLessThan(1);
  // Whatever the page's own text is like.
  await page.addStyleTag({ content: 'body { font-size: 40px; line-height: 3 }' });
  expect(await heights()).toEqual([full, empty]);
});

test('several on one page are drawn by one engine, each with its results', async ({ page }) => {
  let workers = 0;
  const engines: string[] = [];
  page.on('worker', () => workers++);
  page.on('request', (request) => request.url().endsWith('.wasm') && engines.push(request.url()));
  await embed(page, 'width: 500px', ['fishbanks', 'population', 'fishbanks']);
  const canvases = page.locator('canvas');
  await expect(canvases).toHaveCount(3);
  for (const canvas of await canvases.all()) {
    await expect.poll(() => results(canvas)).toBeGreaterThan(10);
  }
  expect([workers, engines.length]).toEqual([1, 1]);
});
