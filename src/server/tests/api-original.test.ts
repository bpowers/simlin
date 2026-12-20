// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The file a project was imported from, over the wire: what is kept of it, who
// is given it, that it goes with its project, and that an import which fails
// half-way leaves nothing. The API is as the harness mounts it, over the
// production tables and a client that refuses what Firestore says it refuses;
// how the real service answers is not established here.

import { createCipheriv } from 'crypto';
import * as fs from 'fs';
import type http from 'http';
import * as path from 'path';

import { describe, it, expect, rs } from '@rstest/core';
import type { Firestore } from 'firebase-admin/firestore';

import { MODEL_FILE_EXTENSIONS } from '@simlin/core/model-file';

import { FirestoreDatabase } from '../models/db-firestore';
import { documentSize, firestoreStandIn, type Row } from './firestore-stand-in';
import { createHarness, login, request, withServer, type Harness, type WireResponse } from './wire-harness';

const TEST = path.join(__dirname, '..', '..', '..', 'test');
const PROJECT = Buffer.from('serialized project bytes').toString('base64');
// A byte order mark, both line ends, a quote, a character of each length in
// UTF-8, and no line end at the end.
const TEXT = '\uFEFF<?xml version="1.0"?>\r\n<!-- "caf\u00e9" \u2014 \u{1F41F} -->\n<xmile/>';
// More than a row holds, of text that does not compress.
const TOO_LARGE = createCipheriv('aes-128-ctr', Buffer.alloc(16), Buffer.alloc(16))
  .update(Buffer.alloc(1_500_000))
  .toString('base64');

interface Kept {
  readonly harness: Harness;
  readonly client: Firestore;
  readonly files: Map<string, Row>;
  readonly projects: Map<string, Row>;
}

function harnessOverFirestore(): Kept {
  const harness = createHarness();
  const { client, rows } = firestoreStandIn();
  const db = new FirestoreDatabase(client);
  Object.assign(harness.db, {
    file: db.file,
    project: db.project,
    deleteProjectAndFiles: db.deleteProjectAndFiles.bind(db),
  });
  return { harness, client, files: rows('files'), projects: rows('project') };
}

const original = (text = TEXT, extension = 'stmx') => ({ text, extension });

/** Asks for things as one person, or as nobody. */
async function as(server: http.Server, who: string | undefined) {
  const cookie: Record<string, string> = who === undefined ? {} : { cookie: await login(server, who) };
  const headers = { ...cookie, 'content-type': 'application/json' };
  const call = (method: string, url: string, body?: unknown): Promise<WireResponse> =>
    request(server, method, `/api${url}`, headers, body === undefined ? undefined : JSON.stringify(body));
  return {
    get: (url: string) => call('GET', url),
    remove: (url: string) => call('DELETE', url),
    post: (url: string, body: unknown) => call('POST', url, body),
    create: (body: Record<string, unknown>) =>
      call('POST', '/projects', { projectName: 'Climate', projectPB: PROJECT, ...body }),
  };
}

describe('the file a project was imported from', () => {
  for (const extension of MODEL_FILE_EXTENSIONS) {
    it(`is kept as it was, and given to the owner of the project (.${extension})`, async () => {
      const { harness, files, projects } = harnessOverFirestore();
      await withServer(harness.app, async (server) => {
        const alice = await as(server, 'alice');
        const created = await alice.create({ original: original(TEXT, extension) });
        expect(created.status).toBe(200);
        expect([projects.size, files.size]).toEqual([1, 2]);

        const project = await alice.get('/projects/alice/climate');
        expect(project.body).toMatchObject({ pb: PROJECT });

        const file = await alice.get('/projects/alice/climate/original');
        expect(file.status).toBe(200);
        expect(file.body).toBe(TEXT);
        // It may be somebody else's markup, and another project can take the name.
        expect(file.headers).toMatchObject({
          'content-type': 'text/plain; charset=utf-8',
          'content-disposition': 'attachment',
          'cache-control': 'no-store',
        });
      });
    });
  }

  it('is told of by its kind alone, wherever the project is', async () => {
    const { harness, projects } = harnessOverFirestore();
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      const created = await alice.create({ original: original(), isPublic: true });
      const row = projects.get('alice|climate')!;
      expect(row.originalFileId).toMatch(/^[0-9a-f]{64}$/);
      harness.db.project.find = async () => [(await harness.db.project.findOne('alice/climate'))!];
      const answers = [
        created.body,
        ((await alice.get('/projects')).body as unknown[])[0],
        (await alice.get('/projects/alice/climate')).body,
        (await (await as(server, 'bob')).get('/projects/alice/climate')).body,
        (await (await as(server, undefined)).get('/projects/alice/climate')).body,
      ];
      for (const answer of answers) {
        expect(answer).toMatchObject({ id: 'alice/climate', fileId: row.fileId, originalExtension: 'stmx' });
        expect(answer).not.toHaveProperty('originalFileId');
      }
    });
  });

  it('stays with the project when that is saved, and goes with it', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      await alice.create({ original: original() });
      await alice.create({ projectName: 'Other', original: original('other') });
      for (const currVersion of [1, 2]) {
        const projectPB = Buffer.from(`edited ${currVersion}`).toString('base64');
        const saved = await alice.post('/projects/alice/climate', { currVersion, projectPB });
        expect(saved.status).toBe(200);
      }
      expect((await alice.get('/projects/alice/climate')).body).toMatchObject({
        version: 3,
        originalExtension: 'stmx',
      });
      expect((await alice.get('/projects/alice/climate/original')).body).toBe(TEXT);

      expect((await alice.remove('/projects/alice/climate')).status).toBe(200);
      expect([...projects.keys()]).toEqual(['alice|other']);
      expect(files.size).toBe(2);
      expect((await alice.get('/projects/alice/other/original')).body).toBe('other');
      // Another project of the name has nothing of the one before.
      expect((await alice.create({})).body).toMatchObject({ originalExtension: '' });
      expect(projects.get('alice|climate')).toMatchObject({ originalFileId: '', originalExtension: '' });
      expect((await alice.get('/projects/alice/climate/original')).status).toBe(404);
    });
  });

  it('is there until the project itself goes, when deleting fails half-way', async () => {
    const { harness, client, files } = harnessOverFirestore();
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      await alice.create({ original: original() });
      await alice.post('/projects/alice/climate', { currVersion: 1, projectPB: PROJECT });
      expect(files.size).toBe(3);
      // What the project does not name goes first, and then the connection.
      const { batch } = client;
      let batches = 0;
      client.batch = () => {
        batches++;
        const commit = () => Promise.reject(new Error('the connection is gone'));
        return batches === 2 ? Object.assign(batch(), { commit }) : batch();
      };
      expect((await alice.remove('/projects/alice/climate')).status).toBe(500);
      expect(files.size).toBe(2);
      expect((await alice.get('/projects/alice/climate')).status).toBe(200);
      expect((await alice.get('/projects/alice/climate/original')).body).toBe(TEXT);
      expect((await alice.remove('/projects/alice/climate')).status).toBe(200);
      expect(files.size).toBe(0);
    });
  });

  it('fits in a row when it is a large model', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    const clearn = fs.readFileSync(path.join(TEST, 'xmutil_test_models', 'C-LEARN v77 for Vensim.mdl'), 'utf8');
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      const created = await alice.create({ original: original(clearn, 'mdl') });
      expect(created.body).toMatchObject({ originalExtension: 'mdl' });
      const { originalFileId } = projects.get('alice|climate') as { originalFileId: string };
      expect(documentSize('files', originalFileId, files.get(originalFileId)!)).toBeLessThan(330_000);
      expect((await alice.get('/projects/alice/climate/original')).body).toBe(clearn);
    });
  });

  for (const isPublic of [true, false]) {
    it(`is nobody else's to have, of a ${isPublic ? 'public' : 'private'} project`, async () => {
      const { harness } = harnessOverFirestore();
      await withServer(harness.app, async (server) => {
        await (await as(server, 'alice')).create({ original: original(), isPublic });
        for (const who of ['bob', undefined]) {
          const other = await as(server, who);
          expect((await other.get('/projects/alice/climate')).status).toBe(isPublic ? 200 : 401);
          const refused = await other.get('/projects/alice/climate/original');
          expect(refused).toMatchObject({ status: 401, body: { error: 'unauthorized' } });
          // Nor is it told whether there is such a project.
          expect(await other.get('/projects/alice/none/original')).toMatchObject({ status: 401, body: refused.body });
        }
      });
    });
  }

  it('is not there for a project that is not, that was not imported, or whose row is gone', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      expect((await alice.get('/projects/alice/climate/original')).status).toBe(404);
      await alice.create({});
      expect((await alice.get('/projects/alice/climate/original')).status).toBe(404);
      await alice.create({ projectName: 'Gone', original: original() });
      expect(files.delete(projects.get('alice|gone')!.originalFileId as string)).toBe(true);
      expect((await alice.get('/projects/alice/gone/original')).status).toBe(404);
    });
  });
});

describe('an import whose file cannot be kept', () => {
  it('goes well without it when the file is too large', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      const created = await alice.create({ original: original(TOO_LARGE) });
      expect(created.status).toBe(200);
      expect(created.body).toMatchObject({ id: 'alice/climate', originalExtension: '' });
      expect(projects.get('alice|climate')).toMatchObject({ originalFileId: '' });
      expect(files.size).toBe(1);
      expect((await alice.get('/projects/alice/climate')).body).toMatchObject({ pb: PROJECT });
    });
  });

  it('goes well without it when storing the file fails', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    const { create } = harness.db.file;
    harness.db.file.create = (id, file) =>
      file.getOriginal_asU8().length > 0
        ? Promise.reject(new Error('the connection is gone'))
        : create.call(harness.db.file, id, file);
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      const created = await alice.create({ original: original() });
      expect(created.status).toBe(200);
      expect(created.body).toMatchObject({ originalExtension: '' });
      expect(projects.get('alice|climate')).toMatchObject({ originalFileId: '' });
      expect(files.size).toBe(1);
    });
  });

  for (const { what, sent } of [
    { what: 'no text', sent: { extension: 'stmx' } },
    { what: 'a text that is none', sent: { text: 7, extension: 'stmx' } },
    { what: 'an empty text', sent: { text: '', extension: 'stmx' } },
    { what: 'no extension', sent: { text: TEXT } },
    { what: 'an extension of no model', sent: { text: TEXT, extension: 'html' } },
    { what: 'nothing at all', sent: null },
  ]) {
    it(`is refused when it is sent with ${what}`, async () => {
      const { harness, files, projects } = harnessOverFirestore();
      await withServer(harness.app, async (server) => {
        const refused = await (await as(server, 'alice')).create({ original: sent });
        expect(refused.status).toBe(400);
        expect(refused.body).toEqual({ error: 'original must have the text and the extension of a model file' });
        expect([files.size, projects.size]).toEqual([0, 0]);
      });
    });
  }
});

describe('an import that makes no project', () => {
  it('leaves neither of its rows when another takes the name meanwhile', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    const { create } = harness.db.project;
    let isFirst = true;
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      harness.db.project.create = async (id, project) => {
        if (isFirst) {
          isFirst = false;
          expect((await alice.create({ original: original('the winner') })).status).toBe(200);
        }
        await create.call(harness.db.project, id, project);
      };
      expect(await alice.create({ original: original() })).toMatchObject({
        status: 400,
        body: { error: 'project name already taken' },
      });
      expect([files.size, projects.size]).toEqual([2, 1]);
      expect((await alice.get('/projects/alice/climate/original')).body).toBe('the winner');
    });
  });

  it('leaves neither of its rows when the project cannot be stored', async () => {
    const { harness, files, projects } = harnessOverFirestore();
    harness.db.project.create = () => Promise.reject(new Error('the connection is gone'));
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      expect((await alice.create({ original: original() })).status).toBe(500);
      expect([files.size, projects.size]).toEqual([0, 0]);
    });
  });

  it('leaves the rows that the same import, made twice in a millisecond, is the other one of', async () => {
    const { harness, files } = harnessOverFirestore();
    const { create } = harness.db.project;
    let isFirst = true;
    await withServer(harness.app, async (server) => {
      const alice = await as(server, 'alice');
      rs.useFakeTimers({ toFake: ['Date'], now: new Date() });
      try {
        harness.db.project.create = async (id, project) => {
          if (isFirst) {
            isFirst = false;
            expect((await alice.create({ original: original() })).status).toBe(200);
          }
          await create.call(harness.db.project, id, project);
        };
        expect((await alice.create({ original: original() })).status).toBe(400);
      } finally {
        rs.useRealTimers();
      }
      expect(files.size).toBe(2);
      expect((await alice.get('/projects/alice/climate')).body).toMatchObject({ pb: PROJECT });
      expect((await alice.get('/projects/alice/climate/original')).body).toBe(TEXT);
    });
  });
});
