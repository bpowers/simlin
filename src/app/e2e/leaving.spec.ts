// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What becomes of the last change when a project is left, or its tab closed,
 * right after it: with an engine and a server that take their time, and with a
 * server that will not have it.
 */

import * as http from 'node:http';

import { expect, test, type Page } from '@playwright/test';

import type { JsonModel, JsonViewElement } from '@simlin/engine';

import { holdWorker, Site } from './site';

let site: Site;
/** How the server takes a save, and what it did, in turn. */
const server = { delay: 0, refuse: 0, silent: false, loseAnswer: false, asked: [] as string[] };

test.beforeAll(async () => {
  site = await Site.start();
  const listener = (site as unknown as { server: http.Server }).server;
  const [answer] = listener.listeners('request') as http.RequestListener[];
  listener.removeAllListeners('request');
  listener.on('request', (request: http.IncomingMessage, response: http.ServerResponse) => {
    const json = (status: number, value: unknown): void => {
      response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    };
    if (request.url === '/api/projects') {
      json(200, []);
    } else if (request.url === '/session') {
      server.asked.push('sign out');
      json(200, {});
    } else if (request.method === 'GET') {
      answer(request, response);
    } else {
      setTimeout(() => {
        // Given up by the browser before it was through.
        if (request.destroyed || server.silent) {
          return;
        }
        server.asked.push('save');
        if (server.loseAnswer) {
          response.end = () => {
            request.socket.destroy();
            return response;
          };
        }
        if (server.refuse > 0) {
          json(server.refuse, { error: 'not now' });
        } else {
          answer(request, response);
        }
      }, server.delay);
    }
  });
});
test.afterAll(async () => {
  await site.stop();
});
test.beforeEach(() => {
  Object.assign(server, { delay: 0, refuse: 0, silent: false, loseAnswer: false, asked: [] });
});

const viewBox = { x: 0, y: 0, width: 1280, height: 900 };
const model = (equation = '1'): Partial<JsonModel> =>
  ({
    auxiliaries: [{ name: 'one', equation }],
    views: [{ viewBox, elements: [{ type: 'aux', uid: 1, name: 'one', x: 400, y: 300, labelSide: 'bottom' }] }],
  }) as unknown as Partial<JsonModel>;

async function place(name: string): Promise<[number, number]> {
  const { x, y } = (await site.saved(name)).views![0].elements![0] as JsonViewElement & { x: number; y: number };
  return [x, y];
}

async function drag(page: Page, from: [number, number], to: [number, number]): Promise<void> {
  await page.mouse.move(...from);
  await page.mouse.down();
  await page.mouse.move(...to, { steps: 6 });
  await page.mouse.up();
}

async function exit(page: Page): Promise<void> {
  await page.getByRole('button', { name: 'Menu' }).click();
  await page.getByRole('link', { name: 'Exit' }).click();
}

const home = (page: Page) => page.getByRole('button', { name: 'New Project' }).first();
const go = (page: Page, to: string): Promise<void> =>
  page.evaluate((path) => window.history.pushState({}, '', path), to);
const editor = (page: Page) => page.locator('.simlin-canvas canvas');

/** Has the browser close the tab, and tells whether it asked first. Asked, it stays unless told to go. */
async function closeTab(page: Page, leave: boolean): Promise<boolean> {
  let asked = false;
  page.once('dialog', (dialog) => {
    asked = dialog.type() === 'beforeunload';
    void (leave ? dialog.accept() : dialog.dismiss());
  });
  await page.close({ runBeforeUnload: true });
  if (page.context().browser()!.browserType().name() === 'webkit') {
    // Playwright's WebKit does not tell of a page that closed without asking.
    await new Promise((resolve) => setTimeout(resolve, 1000));
  } else {
    await expect.poll(() => asked || page.isClosed()).toBe(true);
  }
  return asked;
}

test('a change made just before leaving is saved, while the person goes on', async ({ page }) => {
  await site.keep('left', model());
  await site.open(page, 'left');
  await holdWorker(page, { delay: 1500 });
  server.delay = 1500;
  // Two changes, so that one still waits behind the other.
  await drag(page, [400, 300], [450, 380]);
  await drag(page, [450, 380], [500, 460]);
  await exit(page);
  await expect(home(page)).toBeVisible({ timeout: 1000 });
  expect(await place('left')).toEqual([400, 300]);
  // Opened again at once, it is shown as it was left, not as the server still has it.
  await go(page, '/me/left');
  await expect(editor(page)).toBeVisible({ timeout: 20_000 });
  expect(await place('left')).toEqual([500, 460]);
  await holdWorker(page, { delay: 0 });
  await drag(page, [500, 460], [520, 460]);
  // By the browser's own button, too.
  await page.goBack();
  await expect(home(page)).toBeVisible({ timeout: 1000 });
  await expect.poll(() => place('left'), { timeout: 10_000 }).toEqual([520, 460]);
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('a change that could not be saved after leaving is told of, and is there to go back to', async ({ page }) => {
  await site.keep('failed', model());
  await site.open(page, 'failed');
  server.refuse = 503;
  await drag(page, [400, 300], [450, 380]);
  await exit(page);
  const notice = page.getByRole('alert');
  await expect(notice).toContainText('Your last changes to failed are not saved');
  expect(await place('failed')).toEqual([400, 300]);
  expect(await closeTab(page, false)).toBe(true);

  server.refuse = 0;
  await notice.getByRole('link', { name: 'Go back to them' }).click();
  await expect(editor(page)).toBeVisible();
  await expect(notice).toHaveCount(0);
  await expect.poll(() => place('failed')).toEqual([450, 380]);
  await drag(page, [450, 380], [450, 400]);
  await expect.poll(() => place('failed')).toEqual([450, 400]);

  // Or to let go of.
  server.refuse = 503;
  await drag(page, [450, 400], [600, 400]);
  await exit(page);
  await notice.getByRole('button', { name: 'Discard them' }).click();
  await expect(notice).toHaveCount(0);
  expect(await closeTab(page, true)).toBe(false);
  expect(await place('failed')).toEqual([450, 400]);
});

test('the browser asks before the tab is closed only while something is not saved', async ({ page }) => {
  await site.keep('asks', model());
  await site.open(page, 'asks');
  // Looked around in and run, but not changed.
  await page.mouse.move(700, 600);
  await page.mouse.wheel(40, 40);
  await page.waitForTimeout(500);
  await page.mouse.wheel(-40, -40);
  await page.reload();
  await expect(editor(page)).toBeVisible();

  await holdWorker(page, { delay: 800 });
  server.delay = 800;
  await drag(page, [400, 300], [450, 380]);
  expect(await closeTab(page, false)).toBe(true);
  await expect.poll(() => place('asks')).toEqual([450, 380]);
  await page.waitForTimeout(300);
  expect(await closeTab(page, true)).toBe(false);
});

test('a save on its way when the tab is closed still arrives', async ({ page, context }) => {
  await context.newPage();
  await site.keep('sent', model());
  await site.open(page, 'sent');
  await page.unrouteAll();
  server.delay = 1500;
  const sent = page.waitForRequest((request) => request.method() === 'POST');
  await drag(page, [400, 300], [450, 380]);
  await sent;
  expect(await closeTab(page, true)).toBe(true);
  await expect.poll(() => page.isClosed()).toBe(true);
  expect(await place('sent')).toEqual([400, 300]);
  await expect.poll(() => place('sent')).toEqual([450, 380]);
});

test('one project is never saved over another that is opened straight from it', async ({ page }) => {
  await site.keep('first', model('111'));
  await site.keep('second', model('222'));
  await site.open(page, 'first');
  await holdWorker(page, { delay: 700 });
  await drag(page, [400, 300], [450, 380]);
  await go(page, '/me/second');
  await expect(editor(page)).toBeVisible();
  await page.waitForTimeout(300);
  await drag(page, [400, 300], [300, 200]);
  await expect.poll(() => place('second')).toEqual([300, 200]);
  expect(await place('first')).toEqual([450, 380]);
  const equations = await Promise.all(
    ['first', 'second'].map(async (n) => (await site.saved(n)).auxiliaries[0].equation),
  );
  expect(equations).toEqual(['111', '222']);
});

for (const [field, y, text] of [
  ['equation', 178, '77'],
  ['units', 242, 'widgets'],
] as const) {
  test(`text typed in the ${field} is saved by leaving, and asked for before the tab is closed`, async ({ page }) => {
    await site.keep('text', model());
    await site.open(page, 'text');
    await exit(page);
    await go(page, '/me/text');
    await expect(editor(page)).toBeVisible();
    await page.mouse.click(400, 300);
    // At a person's pace: in WebKit a field that is drawn again within 0.1 s of
    // the click that put the caret in it loses that, and the equation's preview
    // comes in a moment after the panel.
    await page.waitForTimeout(400);
    await page.mouse.click(1000, y);
    await page.keyboard.type(text);
    const shown = await page.evaluate(() => document.activeElement!.textContent!.replace('\uFEFF', ''));
    expect(shown).toContain(text);
    expect(await closeTab(page, false)).toBe(true);
    await page.goBack();
    await expect(home(page)).toBeVisible();
    await expect.poll(async () => (await site.saved('text')).auxiliaries[0][field]).toBe(shown);
    // The page hears of it a moment after the server has it.
    await page.waitForTimeout(300);
    expect(await closeTab(page, true)).toBe(false);
  });
}

test('a name being typed is saved by leaving, and asked for before the tab is closed', async ({ page }) => {
  await site.keep('named', model());
  await site.open(page, 'named');
  await exit(page);
  await go(page, '/me/named');
  await expect(editor(page)).toBeVisible();
  await page.getByRole('button', { name: 'hide or show editor tools' }).click();
  await page.getByRole('button', { name: 'Stock', exact: true }).click();
  await page.mouse.click(600, 500);
  await page.keyboard.type('caught');
  expect(await closeTab(page, false)).toBe(true);
  await page.goBack();
  await expect(home(page)).toBeVisible();
  await expect.poll(async () => (await site.saved('named')).stocks?.map(({ name }) => name)).toEqual(['caught']);
  // The page hears of it a moment after the server has it.
  await page.waitForTimeout(300);
  expect(await closeTab(page, true)).toBe(false);
});

test('a stop time typed in the menu is saved by leaving, and asked for before the tab is closed', async ({ page }) => {
  await site.keep('time', model());
  await site.open(page, 'time');
  await exit(page);
  await go(page, '/me/time');
  await page.getByRole('button', { name: 'Menu' }).click();
  await page.getByLabel('Stop Time').fill('55');
  expect(await closeTab(page, false)).toBe(true);
  await page.goBack();
  await expect(home(page)).toBeVisible();
  await expect.poll(() => server.asked).toEqual(['save']);
  await go(page, '/me/time');
  await page.getByRole('button', { name: 'Menu' }).click();
  await expect(page.getByLabel('Stop Time')).toHaveValue('55');
  expect(await closeTab(page, true)).toBe(false);
});

test('changes that were kept are not saved over another project of that name', async ({ page }) => {
  await site.keep('again', model('111'));
  await site.open(page, 'again');
  server.refuse = 503;
  await drag(page, [400, 300], [450, 380]);
  await exit(page);
  await expect(page.getByRole('alert')).toContainText('Your last changes to again are not saved');
  server.refuse = 0;
  // Deleted elsewhere, and made again: at version 1, as the first one was.
  await site.keep('again', model('222'));
  await page.getByRole('link', { name: 'Go back to them' }).click();
  await expect(page.getByRole('alert')).toContainText('This project changed somewhere else');
  await drag(page, [450, 380], [460, 390]);
  await page.waitForTimeout(500);
  expect((await site.saved('again')).auxiliaries[0].equation).toBe('222');
  expect(await place('again')).toEqual([400, 300]);
});

test('a save whose answer is lost is known to be saved', async ({ page }) => {
  await site.keep('answer', model());
  await site.open(page, 'answer');
  server.loseAnswer = true;
  await drag(page, [400, 300], [450, 380]);
  await expect.poll(() => place('answer')).toEqual([450, 380]);
  server.loseAnswer = false;
  await drag(page, [450, 380], [460, 390]);
  await expect.poll(() => place('answer')).toEqual([460, 390]);
  await expect(page.getByRole('alert')).toHaveCount(0);
  server.loseAnswer = true;
  await drag(page, [460, 390], [470, 390]);
  await exit(page);
  await expect.poll(() => place('answer')).toEqual([470, 390]);
  await page.waitForTimeout(500);
  await expect(page.getByRole('alert')).toHaveCount(0);
  expect(await closeTab(page, true)).toBe(false);
});

async function signOut(page: Page): Promise<void> {
  await page.locator('button[aria-haspopup=true]').click();
  await page.getByRole('menuitem', { name: 'Logout' }).click();
}

test('signing out waits for the project that was just left', async ({ page }) => {
  await site.keep('out', model());
  await site.open(page, 'out');
  server.delay = 3000;
  await drag(page, [400, 300], [450, 380]);
  await exit(page);
  await signOut(page);
  await expect(page.getByRole('dialog')).toContainText('Saving your last changes');
  await expect.poll(() => server.asked).toEqual(['save', 'sign out']);
  expect(await place('out')).toEqual([450, 380]);
});

test('signing out asks when a save fails, or does not end', async ({ page }) => {
  await site.keep('stuck', model());
  await site.open(page, 'stuck');
  Object.assign(server, { delay: 800, refuse: 503 });
  await drag(page, [400, 300], [450, 380]);
  await exit(page);
  await signOut(page);
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('could not be saved');
  await dialog.getByRole('button', { name: 'Stay signed in' }).click();
  await page.getByRole('link', { name: 'Go back to them' }).click();
  Object.assign(server, { delay: 0, refuse: 0, silent: true });
  await expect(editor(page)).toBeVisible();
  await exit(page);
  await signOut(page);
  await expect(dialog).toContainText('Saving your last changes');
  await expect(dialog).toContainText('are not saved yet', { timeout: 8000 });
  expect(server.asked).not.toContain('sign out');
  await dialog.getByRole('button', { name: 'Sign out without them' }).click();
  await expect.poll(() => server.asked).toContain('sign out');
  expect(await closeTab(page, true)).toBe(false);
});
