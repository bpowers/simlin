// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// ProjectSaver against a server that keeps one project and refuses a save over
// another version, as src/server/api.ts does, and whose answers can be lost
// after it saved or before. Projects are single bytes. In a browser:
// src/app/e2e/leaving.spec.ts.

import { describe, it, expect, afterEach, beforeEach, rs } from '@rstest/core';

import { fromUint8Array, toUint8Array } from '@simlin/core/base64';

import type { SaveResult } from '../hosted-web-editor-core';
import { ProjectSaver, type ServerCopy } from '../project-saver';

const bytes = (n: number): Uint8Array => new Uint8Array([n]);

/** What becomes of the next requests, in turn: done and answered, done and not answered, not done, or refused with a status. */
type Fate = 'ok' | 'lost after' | 'lost before' | number;
let [stored, version] = [1, 1];
let fates: Fate[] = [];
let asked: string[] = [];

const { fetch } = globalThis;
beforeEach(() => {
  [stored, version, fates, asked] = [1, 1, [], []];
  globalThis.fetch = rs.fn(async (_path: string, init?: RequestInit) => {
    const fate = fates.shift() ?? 'ok';
    asked.push(init?.method ?? 'GET');
    const answer = (status: number, body: unknown): Response => ({ status, json: async () => body }) as Response;
    if (fate === 'lost before') {
      throw new TypeError('Failed to fetch');
    }
    if (typeof fate === 'number') {
      return answer(fate, { error: 'no' });
    }
    if (init === undefined) {
      return answer(200, { pb: fromUint8Array(bytes(stored)), version });
    }
    const { currVersion, projectPB } = JSON.parse(init.body as string) as { currVersion: number; projectPB: string };
    if (currVersion !== version) {
      return answer(409, { error: 'old version' });
    }
    [stored, version] = [toUint8Array(projectPB)[0], version + 1];
    if (fate === 'lost after') {
      throw new TypeError('Failed to fetch');
    }
    return answer(200, { version });
  }) as unknown as typeof globalThis.fetch;
});
afterEach(() => {
  globalThis.fetch = fetch;
});

const saver = (known: Partial<ServerCopy> = {}): ProjectSaver =>
  new ProjectSaver({ base: '', username: 'me', projectName: 'fish' }, { stored: bytes(1), inDoubt: false, ...known });
const save = (s: ProjectSaver, n: number, over: number): Promise<SaveResult> =>
  s.save({ format: 'protobuf', data: bytes(n) }, over);
const reason = (result: SaveResult): string => (result.kind === 'saved' ? `saved ${result.version}` : result.reason);

describe('saving a project', () => {
  it('asks nothing more of a save that goes well, or that the server refuses for what it is', async () => {
    const s = saver();
    expect(await save(s, 2, 1)).toEqual({ kind: 'saved', version: 2 });
    for (const [status, why] of [
      [401, 'unauthorized'],
      [413, 'too-large'],
    ] as const) {
      fates = [status];
      expect(reason(await save(s, 3, 2))).toBe(why);
    }
    expect(asked).toEqual(['POST', 'POST', 'POST']);
    expect(s.serverCopy).toEqual({ stored: bytes(2), inDoubt: false });
  });

  it('knows a save that was made although its answer was lost', async () => {
    const s = saver();
    fates = ['lost after'];
    expect(reason(await save(s, 2, 1))).toBe('saved 2');
    expect(reason(await save(s, 3, 2))).toBe('saved 3');
    expect(asked).toEqual(['POST', 'GET', 'POST']);
  });

  it('knows a save that was not made, and makes the next one', async () => {
    for (const fate of ['lost before', 503] as const) {
      [stored, version] = [1, 1];
      const s = saver();
      fates = [fate];
      expect(reason(await save(s, 2, 1))).toBe('other');
      expect(s.serverCopy.inDoubt).toBe(false);
      expect(reason(await save(s, 3, 1))).toBe('saved 2');
      expect(stored).toBe(3);
    }
  });

  it('is in doubt while the server cannot be asked, and then looks before it saves', async () => {
    // Made, and not known to be: the next save goes over it.
    const s = saver();
    fates = ['lost after', 'lost before'];
    expect(reason(await save(s, 2, 1))).toBe('lost');
    expect(s.serverCopy).toEqual({ stored: bytes(1), unanswered: bytes(2), inDoubt: true });
    asked = [];
    fates = ['lost before'];
    expect(reason(await save(s, 3, 1))).toBe('lost');
    expect(asked).toEqual(['GET']);
    expect(reason(await save(s, 3, 1))).toBe('saved 3');
    // Or it is the very one that is saved again.
    fates = ['lost after', 'lost before'];
    expect(reason(await save(s, 4, 3))).toBe('lost');
    asked = [];
    expect(reason(await save(s, 4, 3))).toBe('saved 4');
    expect(asked).toEqual(['GET']);
  });

  it('goes over a save of its own that was made only after it had looked', async () => {
    const s = saver();
    fates = ['lost before'];
    expect(reason(await save(s, 2, 1))).toBe('other');
    [stored, version] = [2, 2];
    expect(reason(await save(s, 3, 1))).toBe('saved 3');
    expect(asked).toEqual(['POST', 'GET', 'POST', 'GET', 'POST']);
  });

  it('never saves over what someone else made, whatever its number', async () => {
    [stored, version] = [9, 2];
    expect(reason(await save(saver(), 2, 1))).toBe('conflict');
    fates = ['lost before'];
    expect(reason(await save(saver(), 2, 2))).toBe('conflict');
    // Deleted and made again under its name: the numbers are the same.
    [stored, version] = [9, 1];
    const kept = saver({ inDoubt: true });
    expect(reason(await save(kept, 2, 1))).toBe('conflict');
    expect(reason(await save(kept, 3, 1))).toBe('conflict');
    expect(stored).toBe(9);
  });

  it('takes up work that was kept, when the server still has what it was made on', async () => {
    expect(reason(await save(saver({ inDoubt: true }), 2, 1))).toBe('saved 2');
    // Someone else made a change and took it back.
    [stored, version] = [1, 7];
    expect(reason(await save(saver({ inDoubt: true }), 2, 1))).toBe('saved 8');
    // An earlier save of the same work, whose answer was lost.
    [stored, version] = [5, 2];
    expect(reason(await save(saver({ inDoubt: true, unanswered: bytes(5) }), 6, 1))).toBe('saved 3');
  });

  it('says so when the session has run out, also when it is only looking', async () => {
    const s = saver({ inDoubt: true });
    fates = [401];
    expect(reason(await save(s, 2, 1))).toBe('unauthorized');
    expect(s.serverCopy.inDoubt).toBe(true);
    fates = ['ok', 409, 'lost before'];
    expect(reason(await save(s, 2, 1))).toBe('lost');
  });
});
