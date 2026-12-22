// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What the new-project form says when the server does not create the project.
// And what it sends of a model file that is imported.
// The form and the engine are the real ones; only the network is replaced.

import * as fs from 'node:fs';
import * as path from 'node:path';

import { afterEach, beforeAll, describe, expect, it, rs } from '@rstest/core';

import * as React from 'react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

import { toUint8Array } from '@simlin/core/base64';
import { Project as EngineProject, configureWasm, ready, resetWasm } from '@simlin/engine';

import { NewProject } from '../NewProject';
import type { User } from '../User';

const json = (status: number, body: unknown) => ({ status, json: async () => body });
// What the body parser, a proxy, or a server that failed answers with.
const page = (status: number) => ({
  status,
  json: async () => {
    throw new SyntaxError('Unexpected token <');
  },
});

const ROWS = [
  {
    what: 'the reason the server gives',
    response: json(400, { error: 'project name already taken' }),
    message: 'project name already taken',
  },
  {
    what: 'that the project is too large',
    response: json(413, { error: 'this project is too large to save' }),
    message: 'this project is too large to save',
  },
  {
    what: 'that the project is too large, when the request never reached the server',
    response: page(413),
    message: 'this project is too large to save',
  },
  {
    what: 'that it failed, when the answer gives no reason',
    response: page(500),
    message: "We couldn't create your project (HTTP 500). Please try again.",
  },
];

describe('the new-project form says', () => {
  const originalFetch = globalThis.fetch;
  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
  });

  for (const { what, response, message } of ROWS) {
    it(what, async () => {
      globalThis.fetch = rs.fn().mockResolvedValue(response) as unknown as typeof fetch;
      const onProjectCreated = rs.fn();
      const user = { id: 'tester' } as unknown as User;
      const { container } = render(<NewProject user={user} onProjectCreated={onProjectCreated} />);
      fireEvent.change(screen.getByLabelText('Project Name'), { target: { value: 'Climate' } });
      fireEvent.click(screen.getByRole('button', { name: 'Create' }));
      await waitFor(() => {
        expect(container.querySelector('#new-project-error')!.textContent).toBe(message);
      });
      expect(onProjectCreated).not.toHaveBeenCalled();
    });
  }
});

const REPO = path.join(__dirname, '..', '..', '..');
const bytesOf = (file: string): Uint8Array<ArrayBuffer> => new Uint8Array(fs.readFileSync(path.join(REPO, file)));
const FISH = 'default_projects/fishbanks/model.xmile';
const TEACUP = 'test/test-models/samples/teacup/teacup.mdl';

describe('a model file that is imported', () => {
  const originalFetch = globalThis.fetch;
  const made = { id: 'tester/climate' };
  let fetchMock: ReturnType<typeof rs.fn>;
  let onProjectCreated: ReturnType<typeof rs.fn>;
  beforeAll(async () => {
    await resetWasm();
    configureWasm({ source: bytesOf('src/engine/core/libsimlin.wasm') });
    await ready();
  });
  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
  });

  /** Opens the form; gives what chooses a file in it. */
  function openForm(): (file: File) => void {
    fetchMock = rs.fn().mockResolvedValue(json(200, made));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    onProjectCreated = rs.fn();
    const user = { id: 'tester' } as unknown as User;
    const { container } = render(<NewProject user={user} onProjectCreated={onProjectCreated} />);
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const input = container.querySelector('#xmile-model-file')!;
    return (file) => void fireEvent.change(input, { target: { files: [file] } });
  }
  function pressCreate(): void {
    fireEvent.change(screen.getByLabelText('Project Name'), { target: { value: 'Climate' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
  }
  const pause = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 50));

  /** The variables of the one project that was sent. */
  async function sent(): Promise<string[]> {
    await waitFor(() => expect(onProjectCreated).toHaveBeenCalledWith(made));
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const { projectPB } = JSON.parse((fetchMock.mock.calls[0][1] as RequestInit).body as string) as {
      projectPB: string;
    };
    const project = await EngineProject.openProtobuf(toUint8Array(projectPB));
    const names = await (await project.mainModel()).getVarNames();
    await project.dispose();
    return names;
  }

  it.each([
    { name: 'fish.xmile', file: FISH, variable: 'catch_per_ship' },
    { name: 'teacup.mdl', file: TEACUP, variable: 'teacup_temperature' },
    { name: 'TEACUP.MDL', file: TEACUP, variable: 'teacup_temperature' },
  ])('is in the project, though Create is pressed before it is read ($name)', async ({ name, file, variable }) => {
    const choose = openForm();
    choose(new File([bytesOf(file)], name));
    pressCreate();
    expect(await sent()).toContain(variable);
  });

  it('makes no project when Create was pressed before it turned out to be none', async () => {
    const choose = openForm();
    choose(new File(['no model'], 'fish.xmile'));
    pressCreate();
    await waitFor(() => expect(screen.getByText(/That model couldn't be imported/)).toBeDefined());
    await pause();
    expect(fetchMock).not.toHaveBeenCalled();
    // It is let go of, and the project can be made without it.
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(onProjectCreated).toHaveBeenCalledWith(made));
    expect(JSON.parse((fetchMock.mock.calls[0][1] as RequestInit).body as string)).toEqual({
      projectName: 'Climate',
      description: '',
    });
  });

  it('is the last one that was chosen, also when the first takes longer to read', async () => {
    const choose = openForm();
    let read!: () => void;
    const held = new Promise<void>((resolve) => (read = resolve));
    const { readAsText } = FileReader.prototype;
    rs.spyOn(FileReader.prototype, 'readAsText').mockImplementationOnce(function (this: FileReader, file: Blob) {
      void held.then(() => readAsText.call(this, file));
    });
    choose(new File([bytesOf(FISH)], 'fish.xmile'));
    choose(new File([bytesOf(TEACUP)], 'teacup.mdl'));
    await pause();
    read();
    await pause();
    pressCreate();
    expect(await sent()).toContain('teacup_temperature');
  });
});
