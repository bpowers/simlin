// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What the new-project form sends of a file that is imported, and what it says
// when the server does not create the project, or creates it without the file.
// The form is the real one, and so is the engine that reads the file; only the
// network is replaced, by answers that src/server/tests/api-original.test.ts
// and api-create-project.test.ts have the server give.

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

describe('a model file that is imported', () => {
  const originalFetch = globalThis.fetch;
  beforeAll(async () => {
    await resetWasm();
    configureWasm({ source: bytesOf('src/engine/core/libsimlin.wasm') });
    await ready();
  });
  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
  });

  interface Sent {
    readonly projectPB: string;
    readonly original?: { readonly text: string; readonly extension: string };
  }
  const made = { id: 'tester/climate', originalExtension: 'xmile' };

  /** Imports a file, and creates the project without waiting for it to be read; gives what was sent. */
  async function create(name: string, contents: Uint8Array<ArrayBuffer>, ...answers: unknown[]) {
    const fetchMock = rs.fn();
    answers.forEach((answer) => fetchMock.mockResolvedValueOnce(answer));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const onProjectCreated = rs.fn();
    const user = { id: 'tester' } as unknown as User;
    const { container } = render(<NewProject user={user} onProjectCreated={onProjectCreated} />);
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    fireEvent.change(container.querySelector('#xmile-model-file')!, {
      target: { files: [new File([contents], name)] },
    });
    fireEvent.change(screen.getByLabelText('Project Name'), { target: { value: 'Climate' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(answers.length));
    const sent = fetchMock.mock.calls.map(([, init]) => JSON.parse((init as RequestInit).body as string) as Sent);
    return { sent, onProjectCreated };
  }

  it.each([
    { name: 'fish.xmile', file: FISH, extension: 'xmile' },
    { name: 'teacup.stmx', file: 'src/pysimlin/tests/fixtures/teacup.stmx', extension: 'stmx' },
    { name: 'old.ITMX', file: FISH, extension: 'itmx' },
    { name: 'teacup.mdl', file: 'test/test-models/samples/teacup/teacup.mdl', extension: 'mdl' },
    // Vensim on some systems, and some systems on their own, write it so.
    { name: 'TEACUP.MDL', file: 'test/test-models/samples/teacup/teacup.mdl', extension: 'mdl' },
  ])('is sent as it is with the project ($name)', async ({ name, file, extension }) => {
    const contents = bytesOf(file);
    const { sent, onProjectCreated } = await create(
      name,
      contents,
      json(200, { ...made, originalExtension: extension }),
    );
    expect(sent).toHaveLength(1);
    expect(sent[0].original!.extension).toBe(extension);
    expect(Buffer.from(sent[0].original!.text).equals(Buffer.from(contents))).toBe(true);
    const project = await EngineProject.openProtobuf(toUint8Array(sent[0].projectPB));
    expect(await project.getModelNames()).toHaveLength(1);
    await project.dispose();
    await waitFor(() => expect(onProjectCreated).toHaveBeenCalledWith({ ...made, originalExtension: extension }));
  });

  it('makes no project when Create was pressed before it turned out to be none', async () => {
    const contents = new Uint8Array(Buffer.from('no model'));
    const { sent, onProjectCreated } = await create('fish.xmile', contents);
    await waitFor(() => expect(screen.getByText(/That model couldn't be imported/)).toBeDefined());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(sent).toEqual([]);
    expect(globalThis.fetch).not.toHaveBeenCalled();
    expect(onProjectCreated).not.toHaveBeenCalled();
  });

  it('is the last one that was chosen, also when that is read sooner', async () => {
    const fetchMock = rs.fn().mockResolvedValue(json(200, made));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const user = { id: 'tester' } as unknown as User;
    const { container } = render(<NewProject user={user} onProjectCreated={() => {}} />);
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const [first, second] = [new File([bytesOf(FISH)], 'first.stmx'), new File([bytesOf(FISH)], 'second.xmile')];
    let read!: () => void;
    const { arrayBuffer } = first;
    first.arrayBuffer = async () => {
      await new Promise<void>((resolve) => (read = resolve));
      return arrayBuffer.call(first);
    };
    const input = container.querySelector('#xmile-model-file')!;
    fireEvent.change(input, { target: { files: [first] } });
    await waitFor(() => expect(read).toBeDefined());
    fireEvent.change(input, { target: { files: [second] } });
    await new Promise((resolve) => setTimeout(resolve, 50));
    read();
    await new Promise((resolve) => setTimeout(resolve, 50));
    fireEvent.change(screen.getByLabelText('Project Name'), { target: { value: 'Climate' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    const sent = JSON.parse((fetchMock.mock.calls[0][1] as RequestInit).body as string) as Sent;
    expect(sent.original!.extension).toBe('xmile');
  });

  it('is sent with the byte order mark it has', async () => {
    const contents = new Uint8Array([0xef, 0xbb, 0xbf, ...bytesOf(FISH)]);
    const { sent } = await create('fish.xmile', contents, json(200, made));
    expect(Buffer.from(sent[0].original!.text).equals(Buffer.from(contents))).toBe(true);
  });

  /** The person is told, and goes on from there. */
  async function isTold(name: string, onProjectCreated: ReturnType<typeof rs.fn>, project: unknown): Promise<void> {
    await waitFor(() => expect(screen.getByRole('heading').textContent).toBe('Your project is ready'));
    expect(document.activeElement).toBe(screen.getByRole('heading'));
    expect(screen.getByText(/downloading this project/).textContent).toBe(
      `Simlin couldn't keep a copy of ${name}, so downloading this project gives you a new XMILE file and not your own.`,
    );
    expect(onProjectCreated).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Open project' }));
    expect(onProjectCreated).toHaveBeenCalledWith(project);
  }

  it('makes a project without it when the two are too large together', async () => {
    const without = { id: 'tester/climate', originalExtension: '' };
    const { sent, onProjectCreated } = await create('fish.xmile', bytesOf(FISH), page(413), json(200, without));
    expect(sent.map(({ original }) => original !== undefined)).toEqual([true, false]);
    expect(sent[1].projectPB).toBe(sent[0].projectPB);
    await isTold('fish.xmile', onProjectCreated, without);
  });

  it('says that the project is too large when it is that without the file', async () => {
    const { onProjectCreated } = await create('fish.xmile', bytesOf(FISH), page(413), page(413));
    await waitFor(() => expect(screen.getByText('this project is too large to save')).toBeDefined());
    expect(onProjectCreated).not.toHaveBeenCalled();
  });

  it.each([
    { what: 'cannot keep it', project: { id: 'tester/climate', originalExtension: '' } },
    { what: 'is an older one', project: { id: 'tester/climate' } },
  ])('is told of when it is not kept, because the server $what', async ({ project }) => {
    const { onProjectCreated } = await create('fish.xmile', bytesOf(FISH), json(200, project));
    await isTold('fish.xmile', onProjectCreated, project);
  });

  it('is not sent when it is not UTF-8, since it could not be given back as it is', async () => {
    // An e with an acute accent, in what Windows and old Macs wrote it.
    const text = Buffer.from(bytesOf(FISH)).toString('latin1').replace('<vendor>', '<vendor>Ren\u00e9 ');
    const contents = new Uint8Array(Buffer.from(text, 'latin1'));
    const without = { id: 'tester/climate', originalExtension: '' };
    const { sent, onProjectCreated } = await create('fish.xmile', contents, json(200, without));
    expect(sent[0].original).toBeUndefined();
    await isTold('fish.xmile', onProjectCreated, without);
  });
});
