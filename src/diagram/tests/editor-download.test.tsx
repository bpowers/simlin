// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What the menu gives a person as a file, with the real Editor and engine: the
 * file they imported with their changes in it, where a host keeps that, and a
 * new XMILE file. The browser's part, which is to save what it is given, is a
 * stub here; src/app/e2e/download.spec.ts has it in the app.
 */

import { it, expect, beforeAll, beforeEach, afterEach, rs } from '@rstest/core';

import { act, fireEvent, screen, within } from '@testing-library/react';

import { MODEL_FILE_EXTENSIONS, type ModelFileExtension } from '@simlin/core/model-file';
import { Project as EngineProject, type JsonModelOperation, type JsonProject } from '@simlin/engine';

import type { EditorProps } from '../Editor';
import type { ImportedFile } from '../imported-file';
import { describeWithEngine, loadEngine } from './support/engine';
import { Person } from './support/person';

// A comment, a page and an indent that no project keeps.
const FILE = `<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>fish</name><vendor>Someone</vendor><product version="1">Some tool</product></header>
  <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <!-- counted in 1998 -->
  <model><variables>
    <aux name="a"><eqn>1</eqn></aux>
    <aux name="b">
        <eqn>2</eqn>
    </aux>
  </variables>
  <views>
    <view type="stock_flow"><aux name="a" x="100" y="100"/><aux name="b" x="300" y="100"/></view>
    <view type="interface"><graph><plot><entity name="b"/></plot></graph></view>
  </views>
  </model>
</xmile>`;
const setEquation = (ident: string, equation: string): JsonModelOperation => ({
  type: 'setEquation',
  payload: { ident, equation },
});

describeWithEngine('a download', () => {
  let project: JsonProject;
  beforeAll(async () => {
    await loadEngine();
    const opened = await EngineProject.open(FILE);
    project = JSON.parse(await opened.serializeJson()) as JsonProject;
    await opened.dispose();
  });

  /** What the browser was given to save, by the names it was given. */
  let downloads: Map<string, Blob>;
  let count = 0;
  beforeEach(() => {
    downloads = new Map();
    count = 0;
    let last: Blob;
    Object.assign(window.URL, { createObjectURL: (blob: Blob) => ((last = blob), 'blob:'), revokeObjectURL: () => {} });
    rs.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      downloads.set(this.download, last);
      count++;
    });
  });
  afterEach(() => Person.leave());

  const importedFile = (over: Partial<ImportedFile> = {}): ImportedFile => ({
    extension: 'stmx',
    read: () => Promise.resolve(new TextEncoder().encode(FILE)),
    ...over,
  });
  async function open(over: Partial<EditorProps>): Promise<Person> {
    const person = await Person.open(project, over);
    fireEvent.click(screen.getByRole('button', { name: 'Menu' }));
    return person;
  }
  const edit = (person: Person, op: JsonModelOperation): Promise<boolean> =>
    person.controller.enqueueModelEdit({
      label: 'edit',
      buildPatch: () => ({ models: [{ name: 'main', ops: [op] }] }),
    });
  async function press(person: Person, name: string): Promise<void> {
    fireEvent.click(screen.getByRole('button', { name }));
    await act(async () => {
      // The file is read first, and then the engine asked.
      await new Promise((resolve) => setTimeout(resolve, 5));
      await person.controller.whenIdle();
    });
  }
  const text = (name: string): Promise<string> => {
    expect([...downloads.keys()]).toEqual([name]);
    return downloads.get(name)!.text();
  };
  const told = (): HTMLElement => screen.getByRole('dialog', { name: /download/ });
  const said = (): string[] => [...told().querySelectorAll('p')].map((p) => p.textContent!);
  const title = (): string => within(told()).getByRole('heading').textContent!;
  const read = (): void => {
    fireEvent.click(within(told()).getByRole('button', { name: 'OK' }));
    expect(screen.queryByRole('dialog', { name: /download/ })).toBeNull();
  };

  it('is the file that was imported, changed where the project was edited', async () => {
    const person = await open({ importedFile: importedFile() });
    const button = screen.getByRole('button', { name: 'Download model' });
    expect(button.getAttribute('aria-describedby')).not.toBeNull();
    const note = document.getElementById(button.getAttribute('aria-describedby')!);
    expect(note!.textContent).toBe('The .stmx file you imported, with your changes');

    await act(() => edit(person, setEquation('a', '7')));
    await press(person, 'Download model');
    // Named by the version that the server has, which a save has moved on.
    expect(await text('test-2.stmx')).toBe(FILE.replace('<eqn>1</eqn>', '<eqn>7</eqn>'));
    expect(screen.queryByRole('dialog', { name: /download/ })).toBeNull();
  });

  it('has the edit in it that is still on its way to the engine', async () => {
    const person = await open({ importedFile: importedFile() });
    const release = person.holdEngine();
    const landed = edit(person, setEquation('b', 'a * 3'));
    fireEvent.click(screen.getByRole('button', { name: 'Download model' }));
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
    expect(downloads.size).toBe(0);
    // Asked again meanwhile, it is one download.
    fireEvent.click(screen.getByRole('button', { name: 'Preparing download…' }));
    release();
    await act(async () => {
      expect(await landed).toBe(true);
      await person.controller.whenIdle();
    });
    expect(count).toBe(1);
    const [name] = downloads.keys();
    expect(await text(name)).toBe(FILE.replace('<eqn>2</eqn>', '<eqn>a * 3</eqn>'));
    expect(screen.getByRole('button', { name: 'Download model' })).toBeDefined();
  });

  it('tells what the file still names that the model has no more, until that is read', async () => {
    const person = await open({ importedFile: importedFile() });
    await act(() => edit(person, { type: 'deleteVariable', payload: { ident: 'b' } }));
    await press(person, 'Download model');
    expect(await text('test-2.stmx')).not.toContain('<eqn>2</eqn>');
    expect(said()).toEqual(["The model has no 'b' any more, and 1 graph in the file still names it."]);
    expect(title()).toBe('About the file you downloaded');
    read();
  });

  it('tells that it is a new file, when the one that was imported cannot take the changes', async () => {
    const person = await open({
      importedFile: importedFile({ read: () => Promise.resolve(new TextEncoder().encode('no XMILE at all')) }),
    });
    await press(person, 'Download model');
    expect(await text('test-1.stmx')).toContain('<vendor>Simlin</vendor>');
    expect(said()).toHaveLength(1);
    expect(said()[0]).toMatch(/^The file was written anew, because .*\.$/);
  });

  it('is none when the file cannot be had, and the person is told why', async () => {
    const person = await open({
      importedFile: importedFile({ read: () => Promise.reject(new Error("We couldn't get the file.")) }),
    });
    await press(person, 'Download model');
    expect(downloads.size).toBe(0);
    // In front of the menu, which on a phone covers the place of a toast.
    expect(title()).toBe('Nothing was downloaded');
    expect(said()).toEqual(["We couldn't get the file."]);
    read();
    // It can be asked for again, and the other file is still to be had.
    await press(person, 'Download as new XMILE file');
    expect(await text('test-1.stmx')).toContain('<vendor>Simlin</vendor>');
    expect(screen.getByRole('button', { name: 'Download model' })).toBeDefined();
  });

  it('is none when the engine cannot write it, and the person is told why', async () => {
    const person = await open({});
    rs.spyOn(EngineProject.prototype, 'toXmile').mockRejectedValue(new Error('failed to export XMILE: no'));
    await press(person, 'Download model');
    expect(downloads.size).toBe(0);
    expect([title(), ...said()]).toEqual(['Nothing was downloaded', 'Failed to export XMILE: no.']);
  });

  it.each(['Download model', 'Download as new XMILE file'])(
    'is none once the engine is lost, and the person is told so (%s)',
    async (button) => {
      const person = await open({ importedFile: importedFile() });
      // An edit lands that cannot be read back, and nothing can be opened again.
      rs.spyOn(EngineProject.prototype, 'serializeJson').mockRejectedValue(new Error('trapped'));
      rs.spyOn(EngineProject, 'openProtobuf').mockRejectedValue(new Error('trapped'));
      await act(() => edit(person, setEquation('a', '7')));
      expect(person.controller.getSnapshot().engineUnavailable).toBe(true);
      await press(person, button);
      expect(downloads.size).toBe(0);
      expect([title(), ...said()]).toEqual([
        'Nothing was downloaded',
        'The model engine stopped working. Reload the page, and then download.',
      ]);
    },
  );

  // Every kind of file there is to import, and whether a project is saved into it.
  const KINDS: Record<ModelFileExtension, boolean> = { mdl: false, stmx: true, itmx: true, xmile: true };
  for (const extension of MODEL_FILE_EXTENSIONS) {
    it(`is ${KINDS[extension] ? 'the' : 'not the'} .${extension} file that was imported`, async () => {
      const person = await open({ importedFile: importedFile({ extension }) });
      expect(screen.queryByRole('button', { name: 'Download as new XMILE file' }) !== null).toBe(KINDS[extension]);
      await press(person, 'Download model');
      if (KINDS[extension]) {
        expect(await text(`test-1.${extension}`)).toBe(FILE);
      } else {
        expect(await text('test-1.stmx')).toContain('<vendor>Simlin</vendor>');
      }
    });
  }

  it('is a new XMILE file, and the only one, where no file is kept', async () => {
    const person = await open({});
    expect(screen.getAllByRole('button', { name: /download/i })).toHaveLength(1);
    expect(screen.queryByText(/you imported/)).toBeNull();
    await press(person, 'Download model');
    const xmile = await text('test-1.stmx');
    expect(xmile).toContain('<vendor>Simlin</vendor>');
    expect(xmile).not.toContain('counted in 1998');
  });
});
