// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// A project saved into the file it was opened from, on the calling thread and
// over a worker, whose messages are copied as `postMessage` copies them. What
// the merge does with every kind of edit is tested in simlin-tests
// (saves_into_xmile.rs); this is that its text, and all it says, comes back.

import { describe, it, expect } from '@rstest/core';

import { readFileSync } from 'fs';
import { join } from 'path';

import type { EngineBackend } from '../src/backend';
import { DirectBackend } from '../src/direct-backend';
import { SimlinSaveFormat, type JsonModelOperation } from '../src/index';
import { Project } from '../src/project';
import { WorkerBackend } from '../src/worker-backend';
import type { WorkerResponse } from '../src/worker-protocol';
import { WorkerServer } from '../src/worker-server';

const WASM = join(__dirname, '..', 'core', 'libsimlin.wasm');
// Six interface pages, which no project keeps.
const STELLA = join(__dirname, '..', '..', '..', 'test', 'conveyors', 'covid19_severity.stmx');

const SMALL = `<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<model><variables>
<aux name="a"><eqn>1</eqn></aux>
<aux name="b"><eqn>2</eqn></aux>
</variables>
<views><view type="interface"><graph><plot><entity name="b"/></plot></graph></view></views>
</model></xmile>`;

function overAWorker(): EngineBackend {
  let answer: (msg: WorkerResponse) => void = () => {};
  const server = new WorkerServer((msg, transfer = []) => {
    const copy = structuredClone(msg, { transfer });
    setTimeout(() => answer(copy), 0);
  });
  return new WorkerBackend(
    (msg, transfer) => {
      const copy = structuredClone(msg, { transfer: transfer ?? [] });
      setTimeout(() => server.handleMessage(copy), 0);
    },
    (callback) => {
      answer = callback;
    },
  );
}

for (const [where, make] of [
  ['on the calling thread', () => new DirectBackend()],
  ['over a worker', overAWorker],
] as const) {
  describe(`a project saved into its file, ${where}`, () => {
    async function opened(file: Uint8Array | string): Promise<Project> {
      const backend = make();
      await backend.init(readFileSync(WASM));
      const bytes = typeof file === 'string' ? new TextEncoder().encode(file) : file;
      return new Project(await backend.projectOpenXmile(bytes), backend);
    }
    const text = (data: Uint8Array): string => new TextDecoder().decode(data);

    it('is the same bytes when nothing was edited', async () => {
      const file = new Uint8Array(readFileSync(STELLA));
      const project = await opened(file);
      const saved = await project.saveInto(file);
      expect(Buffer.from(saved.data).equals(Buffer.from(file))).toBe(true);
      expect([saved.writtenAnew, saved.warnings]).toEqual([undefined, []]);
      // The caller's copy is still its own.
      expect(file.length).toBeGreaterThan(80_000);
      await project.dispose();
    });

    it('differs where it was edited, and says what still names a deleted variable', async () => {
      const project = await opened(SMALL);
      const edit = (op: JsonModelOperation) =>
        project.applyPatch({ models: [{ name: 'main', ops: [op] }] }, { allowErrors: true });
      const edited = SMALL.replace('<eqn>1</eqn>', '<eqn>3</eqn>');
      await edit({ type: 'setEquation', payload: { ident: 'a', equation: '3' } });
      expect(text((await project.saveInto(SMALL)).data)).toBe(edited);

      await edit({ type: 'deleteVariable', payload: { ident: 'b' } });
      const saved = await project.saveInto(edited);
      expect(text(saved.data)).toBe(edited.replace('<aux name="b"><eqn>2</eqn></aux>\n', ''));
      expect(saved.writtenAnew).toBeUndefined();
      expect(saved.warnings).toEqual(["the model has no 'b' any more, and 1 graph in the file still names it"]);
      await project.dispose();
    });

    it('is written anew when the file is none a project opens from, and says so', async () => {
      const project = await opened(SMALL);
      const saved = await project.saveInto(new Uint8Array([0xff, 0xfe]));
      expect(text(saved.data)).toContain('<vendor>Simlin</vendor>');
      expect(saved.writtenAnew).toMatch(/^the file was written anew, because /);
      expect(saved.warnings).toEqual([]);
      await project.dispose();
    });

    it('is refused for a format that no file of a model has', async () => {
      const project = await opened(SMALL);
      await expect(project.saveInto(SMALL, SimlinSaveFormat.Json)).rejects.toThrow();
      // The project is still there.
      expect(await project.modelCount()).toBe(1);
      await project.dispose();
    });
  });
}
