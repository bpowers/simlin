// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A model file goes in and comes out again: what is downloaded of a project that
 * was imported is the file it was imported from, changed only where the person
 * changed the model.
 */

import * as fs from 'node:fs';
import * as path from 'node:path';

import { expect, test, type Download, type Page } from '@playwright/test';

import { Site } from './site';

// Of Stella, with six interface pages, which Simlin does not show.
const STELLA = path.resolve(__dirname, '../../../test/conveyors/covid19_severity.stmx');

let site: Site;
test.beforeAll(async () => {
  site = await Site.start();
});
test.afterAll(async () => {
  await site.stop();
});

async function importFile(page: Page, name: string, file: string | { name: string; buffer: Buffer }): Promise<void> {
  await site.visit(page, '/new');
  await page.getByLabel('Project Name').fill(name);
  await page.getByRole('button', { name: 'Advanced' }).click();
  const chosen = typeof file === 'string' ? file : { ...file, mimeType: 'application/octet-stream' };
  await expect(page.getByRole('status')).toHaveText('');
  await page.locator('#xmile-model-file').setInputFiles(chosen);
  if (typeof file === 'string') {
    await expect(page.getByRole('status')).toHaveText(
      `Simlin keeps a copy of ${path.basename(file)}, so that you can download it with your changes. Only you can get it.`,
    );
  }
  await page.getByRole('button', { name: 'Create' }).click();
}

async function download(page: Page, button: string): Promise<{ name: string; text: string }> {
  const coming: Promise<Download> = page.waitForEvent('download');
  await page.getByRole('button', { name: button }).click();
  const file = await coming;
  return { name: file.suggestedFilename(), text: fs.readFileSync(await file.path(), 'utf8') };
}

test('a Stella file is given back with only the edited equation changed', async ({ page }) => {
  const original = fs.readFileSync(STELLA, 'utf8');
  await importFile(page, 'Severity', STELLA);
  await expect(page.locator('.simlin-canvas canvas')).toBeVisible({ timeout: 60_000 });

  await page.getByRole('button', { name: 'Menu' }).click();
  await expect(page.getByText('The .stmx file you imported, with your changes')).toBeVisible();
  expect(await download(page, 'Download model')).toEqual({ name: 'severity-1.stmx', text: original });
  await page.getByRole('button', { name: 'Close' }).first().click();

  // Looked around in, which is no change.
  await page.mouse.move(300, 600);
  await page.mouse.wheel(60, 40);
  await page.getByRole('combobox').fill('global change duration');
  await page.getByRole('option', { name: 'global change duration' }).click();
  await page.waitForTimeout(400);
  await page.mouse.click(1000, 178);
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.type('21');
  // Not all of it gets into the field in WebKit, which can lose the caret there
  // just after the click (leaving.spec.ts). What is in it is what counts here.
  const shown = await page.evaluate(() => document.activeElement!.textContent!.replace('\uFEFF', ''));
  expect(shown).toMatch(/^\d+$/);
  expect(shown).not.toBe('14');
  // Straight from the text to the menu.
  await page.getByRole('button', { name: 'Menu' }).click();
  const edited = await download(page, 'Download model');
  const [before, after] = [original.split('\n'), edited.text.split('\n')];
  expect(after.length).toBe(before.length);
  expect(before.flatMap((line, i) => (line === after[i] ? [] : [[line.trim(), after[i].trim()]]))).toEqual([
    ['<eqn>14</eqn>', `<eqn>${shown}</eqn>`],
  ]);

  // The other one is of the model alone.
  const anew = await download(page, 'Download as new XMILE file');
  expect(anew.name).toMatch(/^severity-\d\.stmx$/);
  expect(anew.text).toContain(`<eqn>${shown}</eqn>`);
  expect([original, anew.text].map((text) => text.split('type="interface"').length - 1)).toEqual([6, 0]);
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('what is to be said of a download is read, and then the menu is as it was', async ({ page }) => {
  await importFile(page, 'Deleted', STELLA);
  await expect(page.locator('.simlin-canvas canvas')).toBeVisible({ timeout: 60_000 });
  // One of the pages has a slider for it.
  await page.getByRole('combobox').fill('global change duration');
  await page.getByRole('option', { name: 'global change duration' }).click();
  await page.getByRole('button', { name: 'Delete' }).click();
  await page.getByRole('button', { name: 'Menu' }).click();
  const button = page.getByRole('button', { name: 'Download model' });
  const dialog = page.getByRole('dialog', { name: 'About the file you downloaded' });
  for (const close of ['OK', 'Escape']) {
    await download(page, 'Download model');
    await expect(dialog).toContainText('1 slider in the file still names it.');
    if (close === 'OK') {
      await dialog.getByRole('button', { name: 'OK' }).click();
    } else {
      await page.keyboard.press('Escape');
    }
    await expect(dialog).toHaveCount(0);
    await expect(button).toBeFocused();
  }
  // It is the menu that the next one closes.
  await page.keyboard.press('Escape');
  await expect(button).toBeHidden();
});

test('a file that cannot be given back is told of before the project opens', async ({ page }) => {
  const text = fs.readFileSync(STELLA, 'latin1').replace('<name>', '<name>Ren\u00e9 ');
  await importFile(page, 'Old', { name: 'old.stmx', buffer: Buffer.from(text, 'latin1') });
  await expect(page.getByText("Simlin couldn't keep a copy of old.stmx")).toBeVisible();
  await page.getByRole('button', { name: 'Open project' }).click();
  await expect(page.locator('.simlin-canvas canvas')).toBeVisible({ timeout: 60_000 });
  await page.getByRole('button', { name: 'Menu' }).click();
  await expect(page.getByRole('button', { name: /download/i })).toHaveCount(1);
  const { name, text: xmile } = await download(page, 'Download model');
  expect(name).toBe('old-1.stmx');
  expect(xmile).toContain('<vendor>Simlin</vendor>');
});
