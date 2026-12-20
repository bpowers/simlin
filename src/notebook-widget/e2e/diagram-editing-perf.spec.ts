// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * How a drag keeps up with the pointer on the largest model in the repo: C-LEARN
 * v77 (~4000 view elements), converted from its `.mdl` by the engine in Node and
 * mounted through the static harness (support.ts), real Editor over real wasm.
 * It drags the stock the most flow ends attach to, and then everything in a
 * selection box as large as the cell, each for about two seconds of pointer
 * moves sent as fast as the page accepts them, and writes `perf.json` to
 * `SIMLIN_JOURNEY_OUTPUT` or `e2e/.output/diagram-editing`:
 * requestAnimationFrame deltas and long animation frames while the pointer
 * moves, and from each release the time until the widget sends the saved
 * project and the longest frame meanwhile.
 *
 * What it asserts: the edits land (the stock where the pointer left it, a
 * snapshot per release). What it reports but does NOT assert: any frame
 * budget. The numbers come from headless Chromium on the machine running the
 * test with synthetic CDP input, so they compare runs on one machine; they do
 * not predict user hardware, touch input, or the app host (which runs the
 * engine in a worker, where the notebook widget runs it on the main thread).
 */

import * as fs from 'node:fs';
import * as path from 'node:path';

import { test, expect, type Page } from '@playwright/test';
import { Project } from '@simlin/engine';

import { canvasOf } from './drawn';
import { mountWidget, repoRoot, serveHarness, widgetState, type HarnessWindow } from './support';

const outDir = process.env.SIMLIN_JOURNEY_OUTPUT ?? path.join(import.meta.dirname, '.output', 'diagram-editing');

interface XY {
  x: number;
  y: number;
}

// Playwright's trace recording snapshots the page on every action; over a
// ~4000-element view that slows the very input pipeline this file measures.
test.use({ trace: 'off' });

interface ClearnElement {
  type: string;
  uid: number;
  x?: number;
  y?: number;
  points?: Array<XY & { attachedToUid?: number }>;
}

interface ClearnView {
  elements: ClearnElement[];
  viewBox?: XY & { width: number; height: number };
  zoom?: number;
}

interface ClearnProject {
  models: Array<{ views: ClearnView[] }>;
}

// In-page recorder state. Times are performance.now() milliseconds.
interface FrameRecorder {
  /** requestAnimationFrame timestamps. */
  frames: number[];
  running: boolean;
  longFrames: Array<{ start: number; duration: number }>;
  observers: PerformanceObserver[];
  /** The release's event timestamp. */
  pointerUpAt: number | undefined;
  /** When the widget handed each snapshot to the kernel (the model's `send`). */
  snapshotAt: number[];
  restore: () => void;
}

const deltasOf = (times: readonly number[]): number[] => times.slice(1).map((t, i) => t - times[i]);

function frameStats(xs: readonly number[]): { n: number; mean: number; p95: number; max: number } {
  if (xs.length === 0) {
    return { n: 0, mean: 0, p95: 0, max: 0 };
  }
  const sorted = [...xs].sort((a, b) => a - b);
  const r = (v: number): number => Math.round(v * 10) / 10;
  return {
    n: xs.length,
    mean: r(xs.reduce((a, b) => a + b, 0) / xs.length),
    p95: r(sorted[Math.ceil(0.95 * sorted.length) - 1]),
    max: r(sorted[sorted.length - 1]),
  };
}

/**
 * Press at `from`, move along a 1.75-turn arc (radius 120 px) for `durationMs`
 * with each move sent as soon as the previous one was accepted (Chromium acks a
 * dispatched mouse event once the page has handled it), finish on the arc's
 * end point, and release. Frames are split at the release: `drag` covers the
 * moves; `release` runs from the pointerup event to the first frame after the
 * widget hands the saved project to the kernel, with a long animation frame
 * that spans the release counted there. Both are stamped in the page, so the
 * test's own polling adds nothing. Chromium's Event Timing does not report
 * pointermove, so frame times are the per-move measure.
 */
async function measureDrag(
  page: Page,
  from: XY,
  durationMs: number,
  modelIndex: number,
): Promise<{
  moves: number;
  dragMs: number;
  drag: { frames: ReturnType<typeof frameStats>; longAnimationFrames: ReturnType<typeof frameStats> };
  release: { toSnapshotMs: number; longestFrameMs: number; longAnimationFrames: ReturnType<typeof frameStats> };
  delta: XY;
}> {
  const radius = 120;
  const along = (fraction: number): XY => {
    const theta = 1.75 * Math.PI * fraction;
    return { x: from.x + radius * Math.sin(theta), y: from.y + (radius * (1 - Math.cos(theta))) / 2 };
  };
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.evaluate((index) => {
    const w = window as unknown as HarnessWindow & { __rec: FrameRecorder };
    const model = w.harness.models[index];
    const send = model.send;
    const rec: FrameRecorder = {
      frames: [],
      running: true,
      longFrames: [],
      observers: [],
      pointerUpAt: undefined,
      snapshotAt: [],
      restore: () => {
        model.send = send;
      },
    };
    const tick = (t: number): void => {
      if (rec.running) {
        rec.frames.push(t);
        requestAnimationFrame(tick);
      }
    };
    requestAnimationFrame(tick);
    try {
      const o = new PerformanceObserver((list) => {
        for (const e of list.getEntries()) {
          rec.longFrames.push({ start: e.startTime, duration: e.duration });
        }
      });
      o.observe({ type: 'long-animation-frame' });
      rec.observers.push(o);
    } catch {
      // Long Animation Frames are Chromium-only; the rAF timestamps still stand.
    }
    window.addEventListener(
      'pointerup',
      (e) => {
        rec.pointerUpAt = e.timeStamp;
      },
      { capture: true, once: true },
    );
    model.send = (content, callbacks, buffers) => {
      if ((content as { type?: unknown } | null)?.type === 'snapshot') {
        rec.snapshotAt.push(performance.now());
      }
      send.call(model, content, callbacks, buffers);
    };
    w.__rec = rec;
  }, modelIndex);
  const start = Date.now();
  let moves = 0;
  for (let elapsed = 0; elapsed < durationMs; elapsed = Date.now() - start) {
    const p = along(elapsed / durationMs);
    await page.mouse.move(p.x, p.y);
    moves++;
  }
  const end = along(1);
  await page.mouse.move(end.x, end.y);
  moves++;
  const dragMs = Date.now() - start;
  await page.mouse.up();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __rec: FrameRecorder }).__rec.snapshotAt.length), {
      timeout: 120_000,
    })
    .toBeGreaterThan(0);
  // Two frames more, so the one that shows the end is in.
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const recorded = await page.evaluate(() => {
    const rec = (window as unknown as { __rec: FrameRecorder }).__rec;
    rec.running = false;
    rec.restore();
    for (const o of rec.observers) {
      for (const e of o.takeRecords()) {
        rec.longFrames.push({ start: e.startTime, duration: e.duration });
      }
      o.disconnect();
    }
    return { frames: rec.frames, longFrames: rec.longFrames, pointerUpAt: rec.pointerUpAt, snapshotAt: rec.snapshotAt };
  });
  expect(recorded.pointerUpAt, 'the release was observed').toBeDefined();
  const up = recorded.pointerUpAt!;
  const saved = recorded.snapshotAt[0];
  const dragFrames = recorded.frames.filter((t) => t <= up);
  // The last frame before the release through the first frame after the
  // snapshot, so a frame the commit blocks is counted whole.
  const firstAfterSave = recorded.frames.findIndex((t) => t > saved);
  const releaseFrames = recorded.frames.slice(
    Math.max(0, dragFrames.length - 1),
    firstAfterSave < 0 ? recorded.frames.length : firstAfterSave + 1,
  );
  const endsBeforeRelease = (f: { start: number; duration: number }): boolean => f.start + f.duration <= up;
  return {
    moves,
    dragMs,
    drag: {
      frames: frameStats(deltasOf(dragFrames)),
      longAnimationFrames: frameStats(recorded.longFrames.filter(endsBeforeRelease).map((f) => f.duration)),
    },
    release: {
      toSnapshotMs: Math.round((saved - up) * 10) / 10,
      longestFrameMs: frameStats(deltasOf(releaseFrames)).max,
      longAnimationFrames: frameStats(recorded.longFrames.filter((f) => !endsBeforeRelease(f)).map((f) => f.duration)),
    },
    delta: { x: end.x - from.x, y: end.y - from.y },
  };
}

/** The project the widget last sent. */
const lastSaved = async (page: Page): Promise<ClearnView> =>
  (
    JSON.parse(
      await page.evaluate(() => {
        const { snapshots } = (window as unknown as HarnessWindow).harness.models[1];
        return snapshots[snapshots.length - 1].json;
      }),
    ) as ClearnProject
  ).models[0].views[0];

test('performance: a stock and a cell full of elements dragged on C-LEARN', async ({ page }) => {
  test.setTimeout(300_000);
  const errors: string[] = [];
  fs.mkdirSync(outDir, { recursive: true });
  page.on('pageerror', (err) => errors.push(`pageerror: ${err.message}`));
  await serveHarness(page);

  // The canvas a PERF_HEIGHT cell gives, measured on a small mount in the
  // other cell (same width): a view seeded with a viewBox of exactly this size
  // opens at that viewBox.
  const PERF_HEIGHT = 700;
  const small = fs.readFileSync(path.join(repoRoot, 'test', 'logistic-growth.sd.json'), 'utf8');
  await mountWidget(page, 'cell2', widgetState(small, { height: PERF_HEIGHT }));
  await expect(canvasOf(page.locator('#cell2'))).toBeVisible({ timeout: 60_000 });
  const { width, height } = (await canvasOf(page.locator('#cell2')).boundingBox())!;
  await page.evaluate(() => (window as unknown as HarnessWindow).harness.models[0].cleanup?.());

  const mdl = fs.readFileSync(path.join(repoRoot, 'test', 'xmutil_test_models', 'C-LEARN v77 for Vensim.mdl'));
  const project = await Project.openVensim(mdl);
  const clearn = JSON.parse(await project.serializeJson()) as ClearnProject;
  await project.dispose();
  const view = clearn.models[0].views[0];
  const byUid = new Map(view.elements.map((e) => [e.uid, e]));
  // The stock the most flow ends attach to: a drag routes every one of them.
  const ends = new Map<number, number>();
  for (const { type, points } of view.elements) {
    if (type === 'flow' && points !== undefined) {
      for (const { attachedToUid } of [points[0], points[points.length - 1]]) {
        const uid =
          attachedToUid !== undefined && byUid.get(attachedToUid)?.type === 'stock' ? attachedToUid : undefined;
        if (uid !== undefined) {
          ends.set(uid, (ends.get(uid) ?? 0) + 1);
        }
      }
    }
  }
  const [targetUid, stockEnds] = [...ends.entries()].sort((a, b) => b[1] - a[1])[0];
  const target = byUid.get(targetUid)!;
  view.viewBox = { x: width / 2 - target.x!, y: height / 2 - target.y!, width, height };
  view.zoom = 1;

  const openStart = Date.now();
  await mountWidget(page, 'cell1', widgetState(JSON.stringify(clearn), { height: PERF_HEIGHT }));
  const canvas = canvasOf(page.locator('#cell1'));
  await expect(canvas).toBeVisible({ timeout: 120_000 });
  const openMs = Date.now() - openStart;
  // The first simulation runs on the main thread after open; wait for its
  // results, which are drawn in blue, so it does not land inside a measurement.
  await expect
    .poll(
      () =>
        canvas.evaluate((el: HTMLCanvasElement) => {
          const { data } = el.getContext('2d')!.getImageData(0, 0, el.width, el.height);
          let blue = 0;
          for (let i = 0; i < data.length; i += 4) {
            // Clouds are a darker blue.
            blue += data[i + 3] > 0 && data[i + 1] - data[i] > 50 ? 1 : 0;
          }
          return blue;
        }),
      { timeout: 120_000 },
    )
    .toBeGreaterThan(20);

  const box = (await canvas.boundingBox())!;
  const middle = { x: box.x + width / 2, y: box.y + height / 2 };
  const stockDrag = await measureDrag(page, middle, 2000, 1);
  const moved = (await lastSaved(page)).elements.find(({ uid }) => uid === targetUid)!;
  // Within a pixel: the arc's points are fractional client pixels, which the
  // input pipeline need not preserve.
  const off = Math.hypot(moved.x! - target.x! - stockDrag.delta.x, moved.y! - target.y! - stockDrag.delta.y);
  expect(off, 'the dragged stock landed where the pointer left it').toBeLessThan(1);

  // A selection box over all of the cell that no chrome covers, from a point
  // where nothing is.
  const before = await lastSaved(page);
  await page.mouse.click(box.x + 6, box.y + height - 130);
  await page.mouse.move(box.x + 6, box.y + height - 130);
  await page.mouse.down();
  await page.mouse.move(box.x + width - 6, box.y + 80, { steps: 20 });
  await page.mouse.up();
  const dragged = { x: middle.x + stockDrag.delta.x, y: middle.y + stockDrag.delta.y };
  const selectionDrag = await measureDrag(page, dragged, 2000, 1);
  const after = new Map((await lastSaved(page)).elements.map((e) => [e.uid, e]));
  const went = before.elements.filter(({ uid, x }) => x !== undefined && Math.abs(after.get(uid)!.x! - x) > 1).length;
  expect(went, 'what the box held moved').toBeGreaterThan(20);

  // What rendered the numbers: headless or not, and which GL backend (a
  // software renderer where no GPU is available).
  const browser = await page.evaluate(() => {
    const gl = document.createElement('canvas').getContext('webgl');
    const info = gl?.getExtension('WEBGL_debug_renderer_info');
    return {
      userAgent: navigator.userAgent,
      webglRenderer: gl && info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : 'no webgl',
      devicePixelRatio: window.devicePixelRatio,
    };
  });
  const perf = {
    model: 'C-LEARN v77',
    viewElements: view.elements.length,
    browser,
    canvas: { width, height },
    openMs,
    stockDrag: { stockEnds, ...stockDrag },
    selectionDrag: { went, ...selectionDrag },
  };
  fs.writeFileSync(path.join(outDir, 'perf.json'), JSON.stringify(perf, null, 2));
  console.log(JSON.stringify(perf, null, 2));
  expect(errors).toEqual([]);
});
