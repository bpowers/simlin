// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** A still picture of a diagram, by the real engine; how it looks on a page is in the app's browser journeys. */

import { describe, it, expect, afterEach, beforeAll, beforeEach, rs } from '@rstest/core';

import * as React from 'react';
import { act, cleanup, fireEvent, render, type RenderResult } from '@testing-library/react';

import { Project } from '@simlin/engine';

import { StaticDiagram, type StaticDiagramProps } from '../StaticDiagram';
import { PROJECT } from './support/behaviour-project';
import { installBrowser, resizeTo } from './support/browser';
import { loadEngine } from './support/engine';
import type { RecordedContext } from './support/recorded-context';

const RUNS = JSON.stringify(PROJECT).replace('no such thing', '3');
const BROKEN = JSON.stringify(PROJECT);

describe('a still diagram', () => {
  beforeAll(async () => {
    await loadEngine();
  });
  beforeEach(() => document.documentElement.style.setProperty('--color-indicator-warning', 'warning'));
  afterEach(() => {
    document.documentElement.removeAttribute('style');
    cleanup();
    rs.restoreAllMocks();
  });

  /** Shows a project, and waits until the engine is done with it. */
  async function show(
    project: StaticDiagramProps['project'],
    strict = false,
  ): Promise<RenderResult & { painted: RecordedContext }> {
    const painted = installBrowser();
    resizeTo(1000, 500);
    const closed = rs.spyOn(Project.prototype, 'dispose');
    const shown = render(<StaticDiagram project={project} />, { wrapper: strict ? React.StrictMode : undefined });
    expect(shown.container.firstChild).toBeNull();
    await act(async () => {
      for (let i = 0; i < 500 && closed.mock.calls.length < (strict ? 2 : 1); i++) {
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
    });
    expect(closed).toHaveBeenCalledTimes(strict ? 2 : 1);
    return { ...shown, painted };
  }
  const names = (painted: RecordedContext): unknown[] =>
    painted
      .marks()
      .filter(({ op }) => op === 'fillText')
      .map(({ args }) => args[0]);
  const lines = (painted: RecordedContext): number =>
    painted.marks().filter(({ op, style }) => op === 'stroke' && style === '#2299dd').length;

  it('draws a project as it is stored, and as JSON, with its results', async () => {
    const opened = await Project.openJson(RUNS);
    const stored = await opened.serializeProtobuf();
    await opened.dispose();
    for (const project of [RUNS, stored]) {
      const { container, painted } = await show(project);
      expect(names(painted)).toEqual(expect.arrayContaining(['A', 'f', 'm', 'x']));
      // Three stocks, two flows, three variables, and an alias of one of them.
      expect(lines(painted)).toBe(9);
      expect([...container.querySelectorAll('li')].map((li) => li.textContent)).toContain('A, stock');
      cleanup();
      rs.restoreAllMocks();
    }
  });

  it('draws one that cannot run without results, and says nothing of what is wrong with it', async () => {
    const said = rs.spyOn(console, 'error').mockImplementation(() => {});
    const { container, painted } = await show(BROKEN);
    expect(names(painted)).toContain('A');
    expect(lines(painted)).toBe(0);
    expect(painted.marks().map(({ style }) => style)).not.toContain('warning');
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector('canvas')).not.toBeNull();
    expect(said).not.toHaveBeenCalled();
  });

  it('is an empty picture of an empty model', async () => {
    const said = rs.spyOn(console, 'error').mockImplementation(() => {});
    const model = { name: 'main', views: [{ elements: [] }] };
    const { container } = await show(JSON.stringify({ ...PROJECT, models: [model] }));
    const canvas = container.querySelector('canvas')!;
    expect(canvas.parentElement!.style.aspectRatio).toBe('');
    expect(canvas.parentElement!.className).toContain('empty');
    expect(said).not.toHaveBeenCalled();
  });

  it('takes up what the engine`s SVG does, and is as large as fits', async () => {
    const { container, painted } = await show(RUNS);
    const opened = await Project.openJson(RUNS);
    const [x, y, width, height] = /viewBox="([^"]+)"/.exec(await opened.renderSvgString('main'))![1].split(' ');
    await opened.dispose();
    const canvas = container.querySelector('canvas')!;
    expect(canvas.parentElement!.style.aspectRatio).toBe(`${width} / ${height}`);
    for (const size of [
      [1000, 500],
      [200, 500],
    ] as const) {
      resizeTo(...size);
      const zoom = Math.min(size[0] / Number(width), size[1] / Number(height));
      expect(painted.transform()).toEqual({ scale: zoom, x: -Number(x) * zoom, y: -Number(y) * zoom });
      expect([canvas.width, canvas.height]).toEqual(size);
    }
  });

  it('is painted finer while the page is printed, and as before afterwards', async () => {
    const { container, painted } = await show(RUNS);
    const canvas = container.querySelector('canvas')!;
    resizeTo(400, 300);
    const { scale } = painted.transform();
    fireEvent(window, new Event('beforeprint'));
    expect([canvas.width, canvas.height]).toEqual([1200, 900]);
    expect(painted.transform().scale).toBe(3 * scale);
    expect(lines(painted)).toBe(9);
    fireEvent(window, new Event('afterprint'));
    expect([canvas.width, canvas.height]).toEqual([400, 300]);
    expect(painted.transform().scale).toBe(scale);
  });

  it('mounts twice, as React`s strict mode has it, and lets go of both projects', async () => {
    const { container, painted } = await show(RUNS, true);
    expect(container.querySelectorAll('canvas')).toHaveLength(1);
    expect(lines(painted)).toBe(9);
  });

  it('says so when there is nothing to show', async () => {
    const said = rs.spyOn(console, 'error').mockImplementation(() => {});
    installBrowser();
    const { container } = render(<StaticDiagram project="not a project" />);
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(container.querySelector('[role="alert"]')!.textContent).toBe('This diagram could not be shown.');
    expect(said).toHaveBeenCalled();
  });

  it('that is gone before the engine is done is not drawn, and its project is let go of', async () => {
    const said = rs.spyOn(console, 'error').mockImplementation(() => {});
    installBrowser();
    const closed = rs.spyOn(Project.prototype, 'dispose');
    render(<StaticDiagram project={RUNS} />).unmount();
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    expect(closed).toHaveBeenCalledTimes(1);
    expect(said).not.toHaveBeenCalled();
  });
});
