// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What the menu's "Download model" gives a person, or tells them, with the real
 * Editor and engine. The browser's part, which is to save what it is given, is a
 * stub here; src/app/e2e/diagram-editor.spec.ts has it in the app.
 */

import { it, expect, beforeAll, beforeEach, afterEach, rs } from '@rstest/core';

import { act, fireEvent, screen } from '@testing-library/react';

import { Project as EngineProject } from '@simlin/engine';

import { describeWithEngine, loadEngine } from './support/engine';
import { PROJECT } from './support/behaviour-project';
import { Person } from './support/person';

describeWithEngine('a download', () => {
  beforeAll(async () => {
    await loadEngine();
  });

  /** The names of the files that the browser was given to save. */
  let downloads: string[];
  let last: Blob;
  beforeEach(() => {
    downloads = [];
    Object.assign(window.URL, { createObjectURL: (blob: Blob) => ((last = blob), 'blob:'), revokeObjectURL: () => {} });
    rs.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });
  });
  afterEach(() => Person.leave());

  // A closed menu stays in the page, moved out of sight.
  const menuIsOpen = (): boolean =>
    screen.getByRole('button', { name: 'Download model' }).closest('.panelHidden') === null;
  async function download(person: Person): Promise<void> {
    fireEvent.click(screen.getByRole('button', { name: 'Menu' }));
    expect(menuIsOpen()).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Download model' }));
    await act(async () => {
      await person.controller.whenIdle();
      await new Promise((resolve) => setTimeout(resolve, 5));
    });
  }

  it('is the model as XMILE, named by the version that the server has', async () => {
    const person = await Person.open(PROJECT);
    await download(person);
    expect(downloads).toEqual(['test-1.stmx']);
    expect(await last.text()).toContain('<vendor>Simlin</vendor>');
    expect(menuIsOpen()).toBe(true);
  });

  it('is none when the engine cannot write it, which is told where the menu was', async () => {
    const person = await Person.open(PROJECT);
    rs.spyOn(EngineProject.prototype, 'toXmile').mockRejectedValue(new Error('failed to export XMILE: no'));
    await download(person);
    expect(downloads).toEqual([]);
    expect(screen.getByText('failed to export XMILE: no')).toBeDefined();
    expect(menuIsOpen()).toBe(false);
  });

  it('is none once the engine is lost, which is told where the menu was', async () => {
    const person = await Person.open(PROJECT);
    // An edit lands that cannot be read back, and nothing can be opened again.
    rs.spyOn(EngineProject.prototype, 'serializeJson').mockRejectedValue(new Error('trapped'));
    rs.spyOn(EngineProject, 'openProtobuf').mockRejectedValue(new Error('trapped'));
    await act(async () => {
      await person.controller.enqueueModelEdit({
        label: 'edit',
        buildPatch: () => ({
          models: [{ name: 'main', ops: [{ type: 'setEquation', payload: { ident: 'x', equation: '7' } }] }],
        }),
      });
    });
    expect(person.controller.getSnapshot().engineUnavailable).toBe(true);
    await download(person);
    expect(downloads).toEqual([]);
    expect(screen.getByText(/nothing was downloaded\. Reload the page/)).toBeDefined();
    expect(menuIsOpen()).toBe(false);
  });
});
