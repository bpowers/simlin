// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The host's part in leaving a project: what it keeps when the last save fails,
// how that comes back, and when the browser asks before the page is closed. The
// Editor is a stub that hands out the props it is given; the controller's part
// is in project-controller-closing.test.ts, and the two together, in a browser,
// in src/app/e2e/leaving.spec.ts.

import * as React from 'react';

import { describe, it, expect, afterEach, beforeEach, rs } from '@rstest/core';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { fromUint8Array } from '@simlin/core/base64';

import type { ProtobufProjectData } from '../Editor';
import * as core from '../hosted-web-editor-core';
import { discard, notSaved, whenClosed } from '../unsaved-projects';

interface EditorProps {
  readonly initialProjectBinary: Uint8Array;
  readonly initialProjectVersion: number;
  readonly initialProjectUnsaved?: boolean;
  readonly onSave: (project: ProtobufProjectData, version: number) => Promise<number | undefined>;
  readonly onUnsaved?: (unsaved: boolean) => void;
  readonly onClose?: (closed: Promise<boolean>) => void;
  readonly onReload?: () => void;
  readonly onDeleteProject?: () => Promise<void>;
  readonly importedFile?: { readonly extension: string };
}
let given: EditorProps | undefined;
rs.mock('../Editor', () => ({
  Editor: (props: EditorProps) => {
    given = props;
    return null;
  },
}));

import { HostedWebEditor } from '../HostedWebEditor';

const PATH = '/api/projects/me/fish';
const project = (byte: number): ProtobufProjectData => ({ format: 'protobuf', data: new Uint8Array([byte]) });

/** What the server answers a save with (0: the connection is lost), and what it was asked. */
let status = 200;
let asked: string[] = [];

async function open(readOnlyMode = false): Promise<() => void> {
  given = undefined;
  const { unmount } = render(
    <HostedWebEditor username="me" projectName="fish" baseURL="" readOnlyMode={readOnlyMode} />,
  );
  await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
  return unmount;
}

/** Leaves the project; the function it gives settles what the Editor says of the end of it. */
function leave(unmount: () => void): (saved: boolean) => Promise<void> {
  let settle!: (saved: boolean) => void;
  // As the controller says while there is something that `closed` is false for.
  given!.onUnsaved!(true);
  given!.onClose!(new Promise((resolve) => (settle = resolve)));
  unmount();
  return async (saved) => {
    settle(saved);
    await whenClosed(PATH);
  };
}

const save = (byte: number, version = 5): Promise<unknown> => act(() => given!.onSave(project(byte), version));

/** Whether the browser would ask before it closes the page. */
function asks(): boolean {
  const event = new Event('beforeunload', { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
}

describe('leaving a project', () => {
  const { fetch } = globalThis;

  beforeEach(() => {
    [status, asked] = [200, []];
    globalThis.fetch = rs.fn(async (path: string, init?: RequestInit) => {
      asked.push(init?.method ?? 'GET');
      if (status === 0) {
        throw new TypeError('Failed to fetch');
      }
      const loaded = { pb: fromUint8Array(new Uint8Array([1])), version: 5, originalExtension: 'itmx' };
      return init === undefined
        ? { status: 200, json: async () => loaded }
        : { status, json: async () => (status < 400 ? { version: 6 } : { error: 'no' }) };
    }) as unknown as typeof globalThis.fetch;
  });
  afterEach(() => {
    globalThis.fetch = fetch;
    discard(PATH);
    rs.restoreAllMocks();
  });

  it('asks from when there is something to save until it is, also after it is left', async () => {
    const unmount = await open();
    expect(given!.initialProjectUnsaved).toBe(false);
    expect(asks()).toBe(false);
    given!.onUnsaved!(true);
    expect(asks()).toBe(true);
    given!.onUnsaved!(false);
    expect(asks()).toBe(false);
    given!.onUnsaved!(true);
    const closed = leave(unmount);
    expect(asks()).toBe(true);
    await closed(true);
    expect(asks()).toBe(false);
    expect(notSaved().kept).toEqual([]);
  });

  for (const [code, reason] of [
    [409, 'conflict'],
    [401, 'unauthorized'],
    [413, 'too-large'],
    [500, 'other'],
    [0, 'lost'],
  ] as const) {
    it(`keeps what the server would not take (${reason}), and gives it to the editor again`, async () => {
      const unmount = await open();
      status = code;
      const closed = leave(unmount);
      await save(7);
      await save(8);
      await closed(false);
      const work = { data: new Uint8Array([8]), version: 5 };
      expect(notSaved().kept).toMatchObject([{ path: PATH, username: 'me', projectName: 'fish', reason, work }]);
      expect(notSaved().kept[0].work!.serverCopy.stored).toEqual(new Uint8Array([1]));
      expect(asks()).toBe(true);

      asked = [];
      await open();
      expect(given).toMatchObject({
        initialProjectBinary: work.data,
        initialProjectVersion: 5,
        initialProjectUnsaved: true,
        importedFile: { extension: 'itmx' },
      });
      expect(asked).toEqual([]);
      expect(notSaved().kept).toEqual([]);
      // It looks at what the server has before it saves over it.
      status = 200;
      await save(8);
      expect(asked).toEqual(['GET', 'POST']);
    });
  }

  it('keeps nothing that the person has let go of while it was being saved', async () => {
    const unmount = await open();
    status = 500;
    const closed = leave(unmount);
    expect(notSaved().saving).toEqual([{ path: PATH, username: 'me', projectName: 'fish' }]);
    await save(7);
    discard(PATH);
    expect(notSaved().saving).toEqual([]);
    await closed(false);
    expect(notSaved().kept).toEqual([]);
    expect(asks()).toBe(false);
  });

  it('opens a project that is still being saved only when that is done', async () => {
    const closed = leave(await open());
    asked = [];
    await open();
    expect(asked).toEqual([]);
    await act(() => closed(true));
    await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
    expect(asked).toEqual(['GET']);
    expect(given!.initialProjectUnsaved).toBe(false);
  });

  it('leaves what is kept where it is for someone who only passes by', async () => {
    const unmount = await open();
    status = 500;
    const closed = leave(unmount);
    await save(7);
    (await open())();
    await closed(false);
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(notSaved().kept).toHaveLength(1);
    // Nor is it for someone who may only read the project.
    await open(true);
    expect(given!.initialProjectBinary).toEqual(new Uint8Array([1]));
    expect([given!.onClose, given!.onUnsaved]).toEqual([undefined, undefined]);
    expect(notSaved().kept).toHaveLength(1);
  });

  it('says so when a change never came to a save, and has nothing to go back to', async () => {
    const closed = leave(await open());
    await closed(false);
    expect(notSaved().kept).toEqual([{ path: PATH, username: 'me', projectName: 'fish', reason: 'other' }]);
    expect(asks()).toBe(false);
    asked = [];
    await open();
    expect(asked).toEqual(['GET']);
    expect(notSaved().kept).toEqual([]);
  });

  it('does not ask a person who chose to reload, or to delete the project', async () => {
    const [reload, home] = [
      rs.spyOn(core, 'reloadPage').mockImplementation(() => {}),
      rs.spyOn(core, 'redirectToHome').mockImplementation(() => {}),
    ];
    await open();
    for (const [how, went] of [
      [() => given!.onReload!(), reload],
      [() => given!.onDeleteProject!(), home],
    ] as const) {
      given!.onUnsaved!(true);
      await act(async () => how());
      expect(went).toHaveBeenCalledTimes(1);
      expect(asks()).toBe(false);
    }
    given!.onUnsaved!(true);
    status = 409;
    await save(7);
    fireEvent.click(screen.getByRole('button', { name: /reload and discard/i }));
    expect(reload).toHaveBeenCalledTimes(2);
    expect(asks()).toBe(false);
  });
});
