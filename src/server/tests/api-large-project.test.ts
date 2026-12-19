// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Creating, saving and loading a project too large for a row as it is, over the
// wire: the API as the harness mounts it, with the files in the production
// table over a client that refuses what Firestore documents that it refuses.
// C-LEARN is the largest model under test/. What this does not establish is how
// the real service answers.

import { createCipheriv } from 'crypto';
import * as fs from 'fs';
import * as path from 'path';

import { describe, it, expect, beforeAll } from '@rstest/core';

import { Project as EngineProject } from '@simlin/engine';

import { FirestoreDatabase } from '../models/db-firestore';
import { documentSize, firestoreStandIn, type Row } from './firestore-stand-in';
import { createHarness, login, request, withServer, type Harness } from './wire-harness';

const CLEARN = path.join(__dirname, '..', '..', '..', 'test', 'xmutil_test_models', 'C-LEARN v77 for Vensim.mdl');

// More than a row holds, of bytes that do not compress.
const TOO_LARGE = createCipheriv('aes-128-ctr', Buffer.alloc(16), Buffer.alloc(16))
  .update(Buffer.alloc(1_100_000))
  .toString('base64');

function harnessWithStoredFiles(): { harness: Harness; files: Map<string, Row> } {
  const harness = createHarness();
  const { client, rows } = firestoreStandIn();
  Object.assign(harness.db, { file: new FirestoreDatabase(client).file });
  return { harness, files: rows('files') };
}

describe('a project too large for a row as it is', () => {
  let clearn = '';
  beforeAll(async () => {
    const project = await EngineProject.openVensim(fs.readFileSync(CLEARN));
    clearn = Buffer.from(await project.serializeProtobuf()).toString('base64');
    await project.dispose();
  });

  const routes = [
    { what: 'created', url: '/api/projects', id: 'alice/climate', body: { projectName: 'Climate' } },
    { what: 'saved', url: '/api/projects/alice/secret', id: 'alice/secret', body: { currVersion: 1 } },
  ];
  for (const { what, url, id, body } of routes) {
    it(`is ${what} compressed, and loads as it was`, async () => {
      const { harness, files } = harnessWithStoredFiles();
      await withServer(harness.app, async (server) => {
        const headers = { cookie: await login(server, 'alice'), 'content-type': 'application/json' };
        const res = await request(server, 'POST', url, headers, JSON.stringify({ ...body, projectPB: clearn }));
        expect(res.status).toBe(200);

        const [fileId, row] = [...files][0];
        expect(harness.projects.get(id)?.getFileId()).toBe(fileId);
        // Far from the limit: 1.2 MB of project in under a third of a row.
        expect(documentSize('files', fileId, row)).toBeLessThan(330_000);

        const loaded = await request(server, 'GET', `/api/projects/${id}`, headers);
        expect((loaded.body as { pb: string }).pb).toBe(clearn);
      });
    });

    it(`is refused as too large when it cannot be ${what} compressed, and nothing changes`, async () => {
      const { harness, files } = harnessWithStoredFiles();
      const before = harness.projects.get(id)?.toObject();
      await withServer(harness.app, async (server) => {
        const headers = { cookie: await login(server, 'alice'), 'content-type': 'application/json' };
        const res = await request(server, 'POST', url, headers, JSON.stringify({ ...body, projectPB: TOO_LARGE }));
        expect(res.status).toBe(413);
        expect(res.body).toEqual({ error: 'this project is too large to save' });
        expect(files.size).toBe(0);
        expect(harness.projects.get(id)?.toObject()).toEqual(before);
      });
    });
  }
});
