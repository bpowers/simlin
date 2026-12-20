// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The diagram editor in a real browser, through the built app: what a
 * person makes with a mouse and a keyboard, and with their fingers, while the
 * engine's worker is slow, and what they see when it refuses an edit.
 *
 * What is on the painted canvas is read from the list it keeps for screen
 * readers, at once, and from what is saved, in the end; then what is painted is
 * compared, pixel by pixel, with the engine's own picture of the same project,
 * which is drawn by other code (`src/simlin-diagram`). What a person can do, one
 * thing at a time, is in the diagram package's tests/diagram-behaviours.test.tsx.
 */

import * as fs from 'node:fs';
import { inflateSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import type { JsonModel, JsonViewElement } from '@simlin/engine';

import { holdWorker, Site } from './site';

let site: Site;
test.beforeAll(async () => {
  site = await Site.start();
});
test.afterAll(async () => {
  await site.stop();
});

// The size of the canvas in the default viewport, so a point of the diagram is
// a point of the page.
const viewBox = { x: 0, y: 0, width: 1280, height: 900 };

const drawn = (page: Page): Promise<string[]> =>
  page.getByRole('list', { name: 'In this diagram' }).getByRole('listitem').allTextContents();
/** What is drawn at once: sooner than the slowed worker has answered. */
const atOnce = (page: Page) => expect.poll(() => drawn(page), { timeout: 1200, intervals: [20] });
const nameField = (page: Page) => page.getByRole('textbox', { name: 'Name', exact: true });
const canvas = (page: Page) => page.locator('.simlin-canvas canvas');
const element = (model: JsonModel, name: string): JsonViewElement & { x: number; y: number } =>
  model.views![0].elements?.find((el) => 'name' in el && el.name === name) as JsonViewElement & {
    x: number;
    y: number;
  };

async function tool(page: Page, name: string): Promise<void> {
  const button = page.getByRole('button', { name, exact: true });
  if (!(await button.isVisible())) {
    await page.getByRole('button', { name: 'hide or show editor tools' }).click();
  }
  await button.click();
}

async function drag(page: Page, from: [number, number], to: [number, number]): Promise<void> {
  await page.mouse.move(...from);
  await page.mouse.down();
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 4 });
  await page.mouse.move(...to, { steps: 4 });
  await page.mouse.up();
}

/** A point or two in the largest of these. */
const SAME = 0.0002;

/**
 * How much of what is painted of a saved project, its results left out, is not
 * in the engine's own picture of it, or the other way round: the share of the
 * dark points of the one with nothing beside them in the other. Letters and
 * edges are smoothed differently in the two, and that is not counted.
 */
async function apart(page: Page, name: string): Promise<number> {
  const size = { width: 1280, height: 900 };
  const { svg, middle } = await site.picture(name);
  await site.lookAt(name, middle, size.width, size.height);
  const other = await page.context().browser()!.newPage({ viewport: size });
  await site.open(other, name, { runs: false });
  await other.addStyleTag({
    content:
      '[data-simlin-editor-root] > :not(.simlin-canvas) { visibility: hidden !important }' +
      '.simlin-canvas, .simlin-canvas * { visibility: visible !important }',
  });
  await other.evaluate(() => document.fonts.ready);
  const shoot = async (): Promise<string> =>
    (await other.locator('.simlin-canvas').first().screenshot()).toString('base64');
  const painted = await shoot();
  // In the page, where its fonts are, over the canvas and at the same place.
  await canvas(other).evaluate(
    (surface, [svg, x, y, width, height]) => {
      const over = document.createElement('div');
      over.innerHTML = svg;
      const picture = over.querySelector('svg')!;
      picture.setAttribute('viewBox', `${x} ${y} ${width} ${height}`);
      picture.setAttribute('width', `${width}`);
      picture.setAttribute('height', `${height}`);
      picture.style.cssText = 'position: absolute; left: 0; top: 0';
      (surface as HTMLElement).style.display = 'none';
      surface.parentElement!.append(over);
    },
    [svg, middle.x - size.width / 2, middle.y - size.height / 2, size.width, size.height] as const,
  );
  const drawn = await shoot();
  await other.close();
  return page.evaluate(
    async (pngs) => {
      const [a, b] = await Promise.all(
        pngs.map(async (png) => {
          const image = new Image();
          image.src = `data:image/png;base64,${png}`;
          await image.decode();
          const ctx = new OffscreenCanvas(image.width, image.height).getContext('2d')!;
          ctx.drawImage(image, 0, 0);
          return ctx.getImageData(0, 0, image.width, image.height);
        }),
      );
      // How much darker than the ground each point is, in 255ths.
      const { width, height } = a;
      const [ink, other] = [a, b].map(({ data }) => {
        const light = (i: number): number => (data[4 * i] + data[4 * i + 1] + data[4 * i + 2]) / 3;
        return Float32Array.from({ length: width * height }, (_, i) => light(0) - light(i));
      });
      const alone = (of: Float32Array, beside: Float32Array): number => {
        let [marks, lone] = [0, 0];
        for (let y = 1; y < height - 1; y++) {
          for (let x = 1; x < width - 1; x++) {
            if (of[y * width + x] >= 40) {
              marks++;
              const around = [-1, 0, 1].flatMap((dy) => [-1, 0, 1].map((dx) => beside[(y + dy) * width + x + dx]));
              lone += Math.max(...around) < 20 ? 1 : 0;
            }
          }
        }
        return lone / marks;
      };
      return Math.max(alone(ink, other), alone(other, ink));
    },
    [painted, drawn],
  );
}

test('a model is made with a mouse and a keyboard while the worker is slow, saved and opened again', async ({
  page,
}) => {
  await site.keep('made', { views: [{ elements: [], viewBox }] });
  await site.open(page, 'made');
  await holdWorker(page, { delay: 1500 });
  const saves = site.saves;

  // Each is there at once, long before the worker has it.
  await tool(page, 'Stock');
  await page.mouse.click(600, 400);
  await expect(nameField(page)).toHaveValue('New Stock');
  await expect(nameField(page)).toBeFocused();
  await page.keyboard.type('Fish');
  await page.keyboard.press('Enter');
  await tool(page, 'Variable');
  await page.mouse.click(500, 550);
  await page.keyboard.type('birth rate');
  await page.keyboard.press('Enter');
  await tool(page, 'Flow');
  await drag(page, [380, 400], [600, 400]);
  await expect(nameField(page)).toHaveValue('New Flow');
  await page.keyboard.type('births');
  await page.keyboard.press('Enter');
  await atOnce(page).toEqual(['births, flow', 'Fish, stock', 'birth rate, variable']);
  await tool(page, 'Link');
  await drag(page, [500, 550], [480, 400]);
  await page.keyboard.press('Escape');

  // A name is opened by a double click on it, below the stock.
  await page.mouse.dblclick(600, 430);
  await expect(nameField(page)).toHaveValue('Fish');
  await page.keyboard.type('Birth Rate');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toHaveText("A variable named 'Birth Rate' already exists");
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.type('Cod 1.5');
  await page.keyboard.press('Enter');
  await atOnce(page).toContain('Cod 1.5, stock');

  await drag(page, [600, 400], [700, 440]);
  // The pipe, pushed across itself.
  await page.mouse.click(420, 400);
  expect(site.saves - saves, 'the worker is still at the first edits').toBeLessThan(3);

  await expect.poll(async () => (await site.saved('made')).stocks?.[0]?.name, { timeout: 60_000 }).toBe('"Cod 1.5"');
  await expect.poll(async () => element(await site.saved('made'), '"Cod 1.5"').x, { timeout: 60_000 }).toBe(700);
  const model = await site.saved('made');
  expect(element(model, '"Cod 1.5"')).toMatchObject({ type: 'stock', x: 700, y: 440 });
  expect(element(model, 'birth rate')).toMatchObject({ type: 'aux', x: 500, y: 550 });
  expect(model.stocks[0].inflows).toEqual(['births']);
  const flow = element(model, 'births');
  const link = model.views![0].elements.find((el) => el.type === 'link');
  expect(link).toMatchObject({ fromUid: element(model, 'birth rate').uid, toUid: flow.uid });
  expect(model.views![0].elements.filter((el) => el.type === 'cloud')).toHaveLength(1);

  // Deleted, and taken back: the window does not move, and the link is there again.
  await holdWorker(page, { delay: 0 });
  await page.mouse.click(500, 550);
  await page.keyboard.press('Delete');
  await atOnce(page).toEqual(['births, flow', 'Cod 1.5, stock']);
  await expect.poll(async () => (await site.saved('made')).auxiliaries ?? []).toEqual([]);
  await page.keyboard.press('ControlOrMeta+z');
  await expect.poll(() => drawn(page)).toEqual(['births, flow', 'Cod 1.5, stock', 'birth rate, variable']);
  await expect.poll(async () => (await site.saved('made')).views![0].elements.length).toBe(5);

  await site.open(page, 'made');
  await expect.poll(() => drawn(page)).toEqual(['births, flow', 'Cod 1.5, stock', 'birth rate, variable']);
  expect(await apart(page, 'made')).toBeLessThan(SAME);
});

test('a flow`s pipe is bent and a link is curved, and both are saved', async ({ page }) => {
  await site.keep('bent', {
    stocks: [
      { name: 'A', initialEquation: '10', inflows: [], outflows: ['f'] },
      { name: 'B', initialEquation: '0', inflows: ['f'], outflows: [] },
    ],
    flows: [{ name: 'f', equation: 'x' }],
    auxiliaries: [{ name: 'x', equation: '1' }],
    views: [
      {
        viewBox,
        elements: [
          { type: 'stock', uid: 1, name: 'A', x: 300, y: 300 },
          { type: 'stock', uid: 2, name: 'B', x: 600, y: 300 },
          {
            type: 'flow',
            uid: 3,
            name: 'f',
            x: 450,
            y: 300,
            points: [
              { x: 322.5, y: 300, attachedToUid: 1 },
              { x: 577.5, y: 300, attachedToUid: 2 },
            ],
          },
          { type: 'aux', uid: 4, name: 'x', x: 450, y: 500, labelSide: 'bottom' },
          { type: 'link', uid: 5, fromUid: 4, toUid: 3 },
        ],
      },
    ],
  } as unknown as JsonModel);
  await site.open(page, 'bent');
  await page.mouse.click(380, 300);
  await drag(page, [380, 300], [382, 200]);
  await page.mouse.click(450, 420);
  await drag(page, [450, 420], [520, 420]);
  await expect
    .poll(async () => (element(await site.saved('bent'), 'f') as unknown as { points: unknown[] }).points.length)
    .toBeGreaterThan(2);
  await expect
    .poll(async () => (await site.saved('bent')).views![0].elements.find((el) => el.uid === 5))
    .toMatchObject({ type: 'link', arc: expect.any(Number) });
  expect(await apart(page, 'bent')).toBeLessThan(SAME);
});

test('all of a name can be read while it is typed, however wide its letters', async ({ page }) => {
  await site.keep('wide', { views: [{ elements: [], viewBox }] });
  await site.open(page, 'wide');
  await tool(page, 'Variable');
  const names = [
    '人口増加率の合計値',
    'WWWWWWWW MMMMM',
    'iiiiiiiii',
    'a rather long name for one',
    'averylongnamewithoutaspaceinitatall',
  ];
  for (const [i, name] of names.entries()) {
    await page.mouse.click(400, 200 + 120 * i);
    await page.keyboard.type(name);
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('and more');
    const hidden = await nameField(page).evaluate((el) => [
      el.scrollWidth - el.clientWidth,
      el.scrollHeight - el.clientHeight,
      // Nor is it larger than it has to be: three lines at most for the one name, and one for the other.
      Math.max(0, el.clientHeight - 4 * 14),
    ]);
    expect(hidden, name).toEqual([0, 0, 0]);
    await page.keyboard.press('Enter');
  }
  await expect
    .poll(async () => (await site.saved('wide')).auxiliaries?.map((aux) => aux.name).sort())
    .toEqual(names.map((name) => `${name}\\nand more`).sort());
});

test('a name being typed is in what is downloaded and in what is left', async ({ page }) => {
  await site.keep('typed', { views: [{ elements: [], viewBox }] });
  await site.open(page, 'typed');
  await tool(page, 'Variable');
  await page.mouse.click(500, 400);
  await page.keyboard.type('caught');
  // One click, on what a person wanted next.
  await page.getByRole('button', { name: 'Menu' }).click();
  const download = page.waitForEvent('download');
  await page.getByRole('button', { name: 'Download model' }).click();
  expect(fs.readFileSync(await (await download).path(), 'utf8')).toContain('caught');
  await page.getByRole('button', { name: 'Close' }).first().click();

  await page.mouse.click(600, 500);
  await page.keyboard.type('also caught');
  await page.getByRole('button', { name: 'Menu' }).click();
  await expect.poll(async () => (await site.saved('typed')).auxiliaries?.length).toBe(2);
  await page.getByRole('link', { name: 'Exit' }).click();
  await expect(page).toHaveURL(`${site.url}/`);
  expect((await site.saved('typed')).auxiliaries.map(({ name }) => name).sort()).toEqual(['also caught', 'caught']);
});

test('a name that is taken gets the keyboard back by a press, and its element is kept by leaving', async ({ page }) => {
  await site.keep('taken', {
    auxiliaries: [{ name: 'one', equation: '1' }],
    views: [{ viewBox, elements: [{ type: 'aux', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' }] }],
  } as unknown as JsonModel);
  await site.open(page, 'taken');
  await tool(page, 'Variable');
  await page.mouse.click(600, 500);
  await page.keyboard.type('one');
  await page.getByRole('combobox').click();
  await expect(page.getByRole('alert')).toHaveText("A variable named 'one' already exists");
  await expect(nameField(page)).not.toBeFocused();
  await page.mouse.click(300, 700);
  await expect(nameField(page)).toBeFocused();
  await page.keyboard.press('End');
  await page.keyboard.type(' more');
  await page.keyboard.press('Enter');
  await expect.poll(async () => (await site.saved('taken')).auxiliaries.map(({ name }) => name)).toContain('one more');

  await page.mouse.click(700, 600);
  await page.keyboard.type('one');
  await page.getByRole('button', { name: 'Menu' }).click();
  await expect(nameField(page)).toHaveCount(0);
  await page.getByRole('link', { name: 'Exit' }).click();
  await expect(page).toHaveURL(`${site.url}/`);
  await expect
    .poll(async () => (await site.saved('taken')).auxiliaries.map(({ name }) => name).sort())
    .toEqual(['New Variable', 'one', 'one more']);
});

test('an edit the worker refuses goes back, says so, and leaves what was saved', async ({ page }) => {
  await site.keep('refused', {
    auxiliaries: [
      { name: 'one', equation: '1' },
      { name: 'two', equation: '2' },
    ],
    views: [
      {
        viewBox,
        elements: [
          { type: 'aux', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' },
          { type: 'aux', uid: 2, name: 'two', x: 600, y: 300, labelSide: 'bottom' },
        ],
      },
    ],
  } as unknown as JsonModel);
  await site.open(page, 'refused');
  // The two variables and all around them, once their results are drawn.
  const picture = () => page.screenshot({ clip: { x: 300, y: 200, width: 400, height: 400 } });
  await page.waitForTimeout(2000);
  const before = await picture();
  await holdWorker(page, { delay: 1500, refuse: 1 });
  const saves = site.saves;
  await drag(page, [400, 300], [420, 500]);
  // Made on top of it, and gone with it.
  await page.mouse.click(600, 300);
  await page.keyboard.press('Delete');
  await atOnce(page).toEqual(['one, variable']);
  await expect(page.getByText('The engine would not have it (1 later edit discarded)', { exact: true })).toBeVisible();
  await expect.poll(() => drawn(page)).toEqual(['one, variable', 'two, variable']);
  await page.mouse.click(900, 700);
  await page.mouse.move(900, 100);
  await expect.poll(async () => Buffer.compare(before, await picture())).toBe(0);
  expect(site.saves).toBe(saves);

  await holdWorker(page, { delay: 0 });
  await drag(page, [400, 300], [420, 500]);
  await expect.poll(async () => element(await site.saved('refused'), 'one')).toMatchObject({ x: 420, y: 500 });
});

test('on a slow line the page says that it loads, until the diagram is there', async ({ page }) => {
  await site.keep('slow', { views: [{ elements: [], viewBox }] });
  const says = page.getByRole('status').filter({ hasText: 'Loading model' });
  site.line = 2500;
  try {
    const opened = site.open(page, 'slow');
    await expect(says).toBeVisible({ timeout: 20_000 });
    await expect(canvas(page)).toHaveCount(0);
    await opened;
    await expect(says).toHaveCount(0);
  } finally {
    site.line = 0;
  }
});

/** The rectangles drawn on a page of a PDF, as wide and as high as they are on paper. */
function rectangles(pdf: Buffer): Array<{ width: number; height: number; sides: number }> {
  const found: Array<{ width: number; height: number; sides: number }> = [];
  for (let at = pdf.indexOf('stream\n'); at !== -1; at = pdf.indexOf('stream\n', at + 1)) {
    let text: string;
    try {
      text = inflateSync(pdf.subarray(at + 7)).toString('latin1');
    } catch {
      // The word is in `endstream` too, and in what is not compressed.
      continue;
    }
    // How long what is one unit across and one unit down comes out.
    const outer: Array<[number, number]> = [];
    let scale: [number, number] = [1, 1];
    const numbers: number[] = [];
    for (const token of text.split(/\s+/)) {
      const [a, , , d] = numbers.slice(-6);
      const [x, y, width, height] = numbers.slice(-4);
      if (token === 'q') {
        outer.push(scale);
      } else if (token === 'Q') {
        scale = outer.pop() ?? [1, 1];
      } else if (token === 'cm') {
        scale = [scale[0] * a, scale[1] * d];
      } else if (token === 're' && x !== undefined && y !== undefined) {
        found.push({
          width: Math.abs(width * scale[0]),
          height: Math.abs(height * scale[1]),
          sides: width / height,
        });
      }
      if (/^-?[\d.]+$/.test(token)) {
        numbers.push(Number(token));
      } else {
        numbers.length = 0;
      }
    }
  }
  return found;
}

test('on paper there is the diagram alone, whole, in its own shape', async ({ page, browserName }) => {
  test.skip(browserName !== 'chromium', 'only Chromium prints for a test');
  await site.keepFile('printed', 'default_projects/fishbanks/model.xmile');
  await site.open(page, 'printed');
  await page.waitForTimeout(1500);
  // Letter, upright: 612 by 792 points.
  const pdf = await page.pdf({ format: 'Letter', printBackground: true });
  // Stocks are 45 by 35, as nothing else is, and the window is 1280 across.
  const stocks = rectangles(pdf).filter(({ sides }) => Math.abs(sides - 45 / 35) < 0.001);
  expect(stocks.length).toBeGreaterThan(2);
  for (const { width, height } of stocks) {
    expect(width / height).toBeCloseTo(45 / 35, 2);
    expect(width).toBeCloseTo((45 * 612) / 1280, 0);
  }
  await page.emulateMedia({ media: 'print' });
  await expect(page.getByRole('button').first()).toBeHidden();
  await page.emulateMedia({ media: 'screen' });
  await expect(page.getByRole('button', { name: 'Undo' })).toBeVisible();
  await expect.poll(() => drawn(page)).toContain('Fish stock, stock');
});

test('the zoom, and undo and redo beside it, are each on one line', async ({ page }) => {
  await site.keep('aligned', { views: [{ elements: [], viewBox }] });
  await site.open(page, 'aligned');
  for (const name of ['Zoom In', 'Undo']) {
    const off = await page.getByRole('button', { name, exact: true }).evaluate((button) => {
      const middle = (el: Element): number => {
        const { top, bottom } = el.getBoundingClientRect();
        return (top + bottom) / 2;
      };
      const card = button.parentElement!;
      const shown = [...card.children].map((el) => el.querySelector('svg') ?? el);
      return shown.map((el) => Math.abs(middle(el) - middle(card)));
    });
    expect(off.length).toBeGreaterThan(2);
    expect(Math.max(...off), `${name}: ${off.join(', ')}`).toBeLessThanOrEqual(0.5);
  }
});

test('the canvas takes up the page`s theme as it changes', async ({ page }) => {
  await site.keep('themed', {
    stocks: [{ name: 'one', initialEquation: '1', inflows: [], outflows: [] }],
    views: [{ viewBox, elements: [{ type: 'stock', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' }] }],
  } as unknown as JsonModel);
  await site.open(page, 'themed');
  // What is painted inside the stock's lower left corner, clear of its results.
  const inside = () =>
    canvas(page).evaluate((el: HTMLCanvasElement) => {
      const { data } = el
        .getContext('2d')!
        .getImageData(381 * window.devicePixelRatio, 315 * window.devicePixelRatio, 1, 1);
      return [...data];
    });
  await expect.poll(inside).toEqual([255, 255, 255, 255]);
  await page.waitForTimeout(1500);
  await page.evaluate(() => document.body.setAttribute('data-theme', 'dark'));
  await expect.poll(async () => (await inside()).slice(0, 3).every((c) => c < 90)).toBe(true);
  await page.evaluate(() => document.body.removeAttribute('data-theme'));
  await expect.poll(inside).toEqual([255, 255, 255, 255]);
});

test('a diagram that cannot be shown says so, keeps what was made, and comes back by an undo or a reload', async ({
  page,
}) => {
  await site.keep('broken', {
    auxiliaries: [
      { name: 'one', equation: '1' },
      { name: 'two', equation: '2' },
    ],
    views: [
      {
        viewBox,
        elements: [
          { type: 'aux', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' },
          { type: 'aux', uid: 2, name: 'two', x: 600, y: 300, labelSide: 'bottom' },
        ],
      },
    ],
  } as unknown as JsonModel);
  // The engine on the page's thread, which draws, can be made to break down as wasm does; the worker's cannot.
  await page.addInitScript(() => {
    const broken = window as unknown as { breaks: boolean };
    const breakable = (instance: WebAssembly.Instance): WebAssembly.Instance => {
      const draw = 'simlin_project_render_scene';
      const own = instance.exports[draw] as (...args: number[]) => number;
      const exports = {
        ...instance.exports,
        [draw]: (...args: number[]) => {
          if (broken.breaks) {
            throw new WebAssembly.RuntimeError('unreachable');
          }
          return own(...args);
        },
      };
      return { exports } as WebAssembly.Instance;
    };
    const { instantiate, instantiateStreaming } = WebAssembly;
    WebAssembly.instantiate = (async (source: WebAssembly.Module, imports?: WebAssembly.Imports) => {
      const made = (await instantiate(source, imports)) as unknown;
      return made instanceof WebAssembly.Instance
        ? breakable(made)
        : {
            ...(made as object),
            instance: breakable((made as WebAssembly.WebAssemblyInstantiatedSource).instance),
          };
    }) as typeof instantiate;
    WebAssembly.instantiateStreaming = async (source, imports) => {
      const { module, instance } = await instantiateStreaming(source, imports);
      return { module, instance: breakable(instance) };
    };
  });
  const breaks = (on: boolean): Promise<void> =>
    page.evaluate((on) => void ((window as unknown as { breaks: boolean }).breaks = on), on);
  await site.open(page, 'broken');
  await drag(page, [400, 300], [450, 420]);
  await page.mouse.click(600, 300);
  await breaks(true);
  await page.keyboard.press('Delete');
  const notice = page.getByRole('alert').filter({ hasText: 'The diagram cannot be shown' });
  await expect(notice).toBeVisible();
  await expect(canvas(page)).toHaveCount(0);
  await expect(notice.getByRole('button', { name: 'Reload' })).toBeVisible();
  await expect(notice).toContainText('Nothing of your work is lost.');
  expect(element(await site.saved('broken'), 'one')).toMatchObject({ x: 450, y: 420 });
  await page.screenshot({ path: test.info().outputPath('notice.png') });

  // What it could not draw is taken back.
  await breaks(false);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => drawn(page)).toEqual(['one, variable', 'two, variable']);
  await expect(notice).toHaveCount(0);

  await breaks(true);
  await page.mouse.click(600, 300);
  await page.keyboard.press('Delete');
  await notice.getByRole('button', { name: 'Reload' }).click();
  await expect.poll(() => drawn(page)).toContain('one, variable');
  await drag(page, [450, 420], [400, 300]);
  await expect.poll(async () => element(await site.saved('broken'), 'one')).toMatchObject({ x: 400, y: 300 });
});

for (const [file, large] of [
  ['default_projects/population/model.xmile', false],
  ['default_projects/logistic-growth/model.xmile', false],
  ['default_projects/fishbanks/model.xmile', false],
  ['default_projects/reliability/model.xmile', false],
  ['test/metasd/WRLD3-03/wrld3-03.mdl', true],
  ['test/xmutil_test_models/C-LEARN v77 for Vensim.mdl', true],
] as const) {
  test(`${file} is painted as the engine draws it`, async ({ page, browserName }) => {
    // Firefox and WebKit put a group's name 4 points lower in an SVG than on a canvas.
    test.skip(large && browserName !== 'chromium', 'the small ones show how a browser draws');
    await site.keepFile('real', file);
    expect(await apart(page, 'real')).toBeLessThan(SAME);
  });
}

test.describe('with fingers', () => {
  test.use({ hasTouch: true });

  type Finger = readonly [number, number];
  /**
   * Puts fingers down and takes them along paths, all at once, and up again.
   * Only Chromium lets a test move real ones; in the others a finger that stays
   * where it is is real, and one that moves is made of events, so what the
   * browser itself would do with it (scroll, zoom, take it over) is not tried.
   */
  async function touch(page: Page, ...paths: Finger[][]): Promise<void> {
    const at = (i: number) => paths.map((path, id) => ({ x: path[i][0], y: path[i][1], id }));
    const still = () => new Promise((resolve) => setTimeout(resolve, 80));
    if (page.context().browser()!.browserType().name() === 'chromium') {
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: at(0) });
      for (let i = 1; i < paths[0].length; i++) {
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: at(i) });
      }
      // Still for a moment, so nothing is flung.
      await still();
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await cdp.detach();
    } else if (paths.length === 1 && paths[0].length === 1) {
      await page.touchscreen.tap(...paths[0][0]);
    } else {
      const send = (type: string, i: number): Promise<void> =>
        page.evaluate(
          ([type, points]) => {
            // Made-up pointers cannot be captured; all goes to the canvas as if they were.
            Element.prototype.setPointerCapture = () => {};
            for (const { x, y, id } of points) {
              const init = { pointerId: 100 + id, pointerType: 'touch', isPrimary: id === 0, clientX: x, clientY: y };
              const buttons = type === 'pointerup' ? 0 : 1;
              document
                .querySelector('.simlin-canvas canvas')!
                .dispatchEvent(new PointerEvent(type, { ...init, buttons, bubbles: true, cancelable: true }));
            }
          },
          [type, at(i)] as const,
        );
      await send('pointerdown', 0);
      for (let i = 1; i < paths[0].length; i++) {
        await send('pointermove', i);
      }
      await still();
      await send('pointerup', paths[0].length - 1);
    }
  }
  const along = (from: Finger, to: Finger): Finger[] =>
    [0, 0.2, 0.4, 0.6, 0.8, 1].map((t) => [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]);

  test('a model is made, moved, bent, looked around in, deleted, undone, saved and opened again', async ({ page }) => {
    await site.keep('touched', { views: [{ elements: [], viewBox }] });
    await site.open(page, 'touched');
    await holdWorker(page, { delay: 1500 });

    await tool(page, 'Stock');
    await touch(page, [[600, 400]]);
    await expect(nameField(page)).toHaveValue('New Stock');
    await page.keyboard.type('Fish');
    await page.keyboard.press('Enter');
    await tool(page, 'Flow');
    await touch(page, along([380, 400], [600, 400]));
    await page.keyboard.type('births');
    await page.keyboard.press('Enter');
    await tool(page, 'Variable');
    await touch(page, [[480, 600]]);
    await page.keyboard.type('rate');
    await page.keyboard.press('Enter');
    await tool(page, 'Link');
    await touch(page, along([480, 600], [480, 400]));
    await page.keyboard.press('Escape');
    await atOnce(page).toEqual(['births, flow', 'Fish, stock', 'rate, variable']);

    // The link is bent by its line, and the pipe pushed across itself.
    await touch(page, [[480, 500]]);
    await touch(page, along([480, 500], [540, 500]));
    await touch(page, [[420, 400]]);
    await touch(page, along([420, 400], [422, 320]));
    const model = () => site.saved('touched');
    await expect
      .poll(async () => (element(await model(), 'births') as unknown as { points?: unknown[] })?.points?.length, {
        timeout: 60_000,
      })
      .toBeGreaterThan(2);
    const link = (await model()).views![0].elements.find((el) => el.type === 'link');
    expect(link).toMatchObject({
      fromUid: element(await model(), 'rate').uid,
      toUid: element(await model(), 'births').uid,
      arc: expect.any(Number),
    });
    await touch(page, along([600, 400], [700, 440]));

    // A tap on nothing closes the details, which lie over where the fingers go.
    await touch(page, [[300, 750]]);
    await expect(page.getByPlaceholder('Enter units...').or(page.getByText('Enter units...'))).toHaveCount(0);
    // One finger on nothing pans; two zoom about what is between them.
    await touch(page, along([900, 700], [860, 670]));
    await touch(page, along([600, 600], [500, 600]), along([800, 600], [900, 600]));
    await expect.poll(async () => element(await site.saved('touched'), 'Fish')?.x, { timeout: 60_000 }).toBe(700);
    // The window is saved with the next edit: twice as large, about 740, 630.
    await holdWorker(page, { delay: 0 });
    const zoomed: Finger = [(700 - 740) * 2 + 700, (440 - 630) * 2 + 600];
    await touch(page, along(zoomed, [zoomed[0] + 40, zoomed[1]]));
    await expect.poll(async () => element(await site.saved('touched'), 'Fish').x).toBe(720);
    const { zoom, viewBox: window } = (await site.saved('touched')).views![0];
    expect(zoom).toBeCloseTo(2, 2);
    expect((740 + window!.x) * zoom!).toBeCloseTo(700, 0);
    expect((630 + window!.y) * zoom!).toBeCloseTo(600, 0);

    // A tap on a name twice opens it.
    const label: Finger = [(720 - 740) * 2 + 700, (440 + 30 - 630) * 2 + 600];
    await touch(page, [label]);
    await touch(page, [label]);
    await expect(nameField(page)).toHaveValue('Fish');
    await page.keyboard.press('Escape');

    await touch(page, [[(720 - 740) * 2 + 700, (440 - 630) * 2 + 600]]);
    await page.keyboard.press('Delete');
    await atOnce(page).toEqual(['births, flow', 'rate, variable']);
    await expect.poll(async () => (await site.saved('touched')).stocks ?? []).toEqual([]);
    await page.getByRole('button', { name: 'Undo' }).click();
    await expect.poll(() => drawn(page)).toEqual(['births, flow', 'Fish, stock', 'rate, variable']);
    await expect.poll(async () => (await site.saved('touched')).stocks?.[0]?.inflows).toEqual(['births']);

    await site.open(page, 'touched');
    await expect.poll(() => drawn(page)).toEqual(['births, flow', 'Fish, stock', 'rate, variable']);
    expect(element(await model(), 'Fish')).toMatchObject({ x: 720, y: 440 });
  });
});
