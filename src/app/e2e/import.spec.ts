// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** A project is made from a model file, and deleting it is thought better of. */

import * as path from 'node:path';

import { expect, test, type Page } from '@playwright/test';

import { Site } from './site';

const WORLD3 = path.resolve(__dirname, '../../../test/metasd/WRLD3-03/wrld3-03.mdl');

let site: Site;
test.beforeAll(async () => {
  site = await Site.start();
});
test.afterAll(async () => {
  await site.stop();
});

/** Presses Create right after choosing the file, which takes half a second to read. */
async function importWorld3(page: Page, name: string): Promise<void> {
  await page.addInitScript(() => {
    const { readAsText } = FileReader.prototype;
    FileReader.prototype.readAsText = function (this: FileReader, file) {
      setTimeout(() => readAsText.call(this, file), 500);
    };
  });
  await site.visit(page, '/new');
  await page.getByLabel('Project Name').fill(name);
  await page.getByRole('button', { name: 'Advanced' }).click();
  await page.locator('#xmile-model-file').setInputFiles(WORLD3);
  await page.getByRole('button', { name: 'Create' }).click();
  await expect(page.locator('.simlin-canvas canvas')).toBeVisible({ timeout: 60_000 });
}

test('a file is imported by whoever presses Create right after choosing it', async ({ page }) => {
  await importWorld3(page, 'World');
  await expect(page).toHaveURL(`${site.url}/me/world`);
  expect((await site.saved('world')).stocks.length).toBeGreaterThan(10);
});

test('the form keeps off the edges of a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await site.visit(page, '/new');
  for (const part of [page.getByRole('heading', { name: 'Create a project' }), page.getByLabel('Project Name')]) {
    const box = (await part.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(8);
    expect(box.x + box.width).toBeLessThanOrEqual(390 - 8);
  }
});

test('Escape closes the question and then the menu, and the keyboard stays where it was', async ({ page }) => {
  await importWorld3(page, 'Asked');
  await page.getByRole('button', { name: 'Menu' }).click();
  const button = page.getByRole('button', { name: 'Delete project' });
  const question = page.getByRole('dialog', { name: /Delete/ });
  for (const close of ['Escape', 'Cancel']) {
    await button.click();
    await expect(question).toBeVisible();
    if (close === 'Escape') {
      await page.keyboard.press('Escape');
    } else {
      await question.getByRole('button', { name: 'Cancel' }).click();
    }
    await expect(question).toHaveCount(0);
    await expect(button).toBeFocused();
  }
  await page.keyboard.press('Escape');
  await expect(button).toBeHidden();
});
