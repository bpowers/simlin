// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A model as large as C-LEARN, opened in the app: its run is worked out in the engine's
 * worker by code that is generated for it, or without where the browser refuses that, and
 * is the same run. That the numbers are those of the interpreter, whatever the model, is
 * src/engine/tests/generated.test.ts; what only a browser can show is that a worker of
 * the app as it is built makes the code.
 */

import * as fs from 'node:fs';
import * as path from 'node:path';

import { expect, test, type Page } from '@playwright/test';

import { Project } from '@simlin/engine';

import { Site } from './site';

const CLEARN = 'test/xmutil_test_models/C-LEARN v77 for Vensim.mdl';

let site: Site;
/** The last value of each variable, as Node has them. */
let expected: [string, number][];

test.beforeAll(async () => {
  site = await Site.start();
  await site.keepFile('clearn', CLEARN);
  const project = await Project.openVensim(fs.readFileSync(path.resolve(__dirname, '..', '..', '..', CLEARN)));
  const run = await (await project.mainModel()).run();
  expected = run.varNames.map((name) => [name, run.getSeries(name).at(-1)!]);
  await project.dispose();
});
test.afterAll(async () => {
  await site.stop();
});

type Watching = Window & { lastValues?: [string, number][] };

/** Has the page keep what the worker answers when it is asked for the results of a run. */
async function watchResults(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, message: { type: string; requestId: number }, ...rest) {
      if (message.type === 'simGetResults') {
        this.addEventListener('message', ({ data }: MessageEvent) => {
          if (data.requestId === message.requestId) {
            const { varNames, stepCount, values } = data.result as {
              varNames: string[];
              stepCount: number;
              values: Float64Array;
            };
            (window as Watching).lastValues = varNames.map((name, i) => [name, values[(i + 1) * stepCount - 1]]);
          }
        });
      }
      return post.call(this, message, ...(rest as [Transferable[]]));
    } as typeof post;
  });
}

for (const refuses of [false, true]) {
  test(`a large model runs ${refuses ? 'where the browser refuses its' : 'by generated'} code`, async ({ page }) => {
    site.beforeWorker = `
      self.asked = 0;
      WebAssembly.Module = new Proxy(WebAssembly.Module, {
        construct(target, [bytes]) {
          self.asked++;
          if (${refuses}) {
            throw new WebAssembly.CompileError('refused');
          }
          return new target(bytes);
        },
      });`;
    await watchResults(page);
    await site.open(page, 'clearn', true);
    const values = () => page.evaluate(() => (window as Watching).lastValues);
    await expect.poll(async () => (await values())?.length, { timeout: 30_000 }).toBe(expected.length);
    expect(await values()).toEqual(expected);

    const asked = await Promise.all(
      page.workers().map((worker) => worker.evaluate(() => (globalThis as unknown as { asked: number }).asked)),
    );
    if (refuses) {
      // It is not asked again.
      expect(asked).toEqual([1]);
    } else {
      expect(asked).toHaveLength(1);
      expect(asked[0]).toBeGreaterThan(10);
    }
  });
}
