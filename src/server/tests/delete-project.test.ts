// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect, rs } from '@rstest/core';
import type { Mock } from '@rstest/core';

import { Request, Response } from 'express';

import { createDeleteProjectHandler, DeleteProjectHandlerDeps } from '../route-handlers';

interface MockProjectRecord {
  getId(): string;
  getOwnerId(): string;
  getIsPublic(): boolean;
  getFileId(): string | undefined;
  getOriginalFileId(): string;
}

function mockProject(id: string, ownerId?: string, originalFileId = ''): MockProjectRecord {
  const owner = ownerId ?? (id.split('/')[0] as string);
  return {
    getId: () => id,
    getOwnerId: () => owner,
    getIsPublic: () => false,
    getFileId: () => 'file-abc',
    getOriginalFileId: () => originalFileId,
  };
}

interface MockDeps {
  deps: DeleteProjectHandlerDeps;
  projectFindOne: Mock;
  projectDeleteCalls: Array<{ projectId: string; namedFileIds: readonly string[] }>;
  previewDeleteCalls: string[];
}

function mockDeps(
  opts: { project?: MockProjectRecord; previewDeleteRejects?: boolean; projectDeleteRejects?: boolean } = {},
): MockDeps {
  const projectDeleteCalls: Array<{ projectId: string; namedFileIds: readonly string[] }> = [];
  const previewDeleteCalls: string[] = [];
  const projectFindOne = rs.fn().mockResolvedValue(opts.project);
  return {
    projectFindOne,
    projectDeleteCalls,
    previewDeleteCalls,
    deps: {
      db: {
        project: {
          findOne: projectFindOne,
        },
        preview: {
          deleteOne: rs.fn(async (id: string) => {
            previewDeleteCalls.push(id);
            if (opts.previewDeleteRejects) {
              throw new Error('preview delete failed');
            }
          }),
        },
        deleteProjectAndFiles: rs.fn(async (projectId: string, namedFileIds: readonly string[]) => {
          projectDeleteCalls.push({ projectId, namedFileIds });
          if (opts.projectDeleteRejects) {
            throw new Error('project delete failed');
          }
        }),
      },
    },
  };
}

interface MockResponse {
  res: Response;
  statusCode: () => number | undefined;
  jsonBody: () => unknown;
}

function mockResponse(): MockResponse {
  let code: number | undefined;
  let body: unknown;
  const res = {
    status: rs.fn((c: number) => {
      code = c;
      return res;
    }),
    json: rs.fn((b: unknown) => {
      body = b;
      return res;
    }),
  } as unknown as Response;
  return { res, statusCode: () => code, jsonBody: () => body };
}

function mockRequest(opts: { username?: string; projectName?: string; userId?: string } = {}): Request {
  const username = opts.username ?? 'alice';
  const projectName = opts.projectName ?? 'climate';
  const authed = opts.userId !== undefined;
  return {
    params: { username, projectName },
    // login stores { id } in the session; the deserialized User (with
    // getId()) lives on req.user. getAuthenticatedUser() requires both.
    session: authed ? { passport: { user: { id: opts.userId } } } : undefined,
    user: authed ? { getId: () => opts.userId } : undefined,
  } as unknown as Request;
}

describe('createDeleteProjectHandler', () => {
  it('deletes the project contents, project doc, and preview doc and returns 200 for the owner', async () => {
    const { deps, projectDeleteCalls, previewDeleteCalls } = mockDeps({ project: mockProject('alice/climate') });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode, jsonBody } = mockResponse();

    await handler(mockRequest({ username: 'alice', projectName: 'climate', userId: 'alice' }), res);

    expect(projectDeleteCalls).toEqual([{ projectId: 'alice/climate', namedFileIds: ['file-abc'] }]);
    expect(previewDeleteCalls).toEqual(['alice/climate']);
    expect(statusCode()).toBe(200);
    expect(jsonBody()).toEqual({});
  });

  it('deletes the file it was imported from with the project that names it', async () => {
    const { deps, projectDeleteCalls } = mockDeps({ project: mockProject('alice/climate', 'alice', 'file-original') });
    const { res, statusCode } = mockResponse();

    await createDeleteProjectHandler(deps)(mockRequest({ userId: 'alice' }), res);

    expect(projectDeleteCalls).toEqual([{ projectId: 'alice/climate', namedFileIds: ['file-abc', 'file-original'] }]);
    expect(statusCode()).toBe(200);
  });

  it('still returns 200 when preview deletion fails', async () => {
    // (route-handlers logs a warning line here on purpose.)
    const { deps, projectDeleteCalls } = mockDeps({
      project: mockProject('alice/climate'),
      previewDeleteRejects: true,
    });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode } = mockResponse();

    await handler(mockRequest({ userId: 'alice' }), res);

    expect(projectDeleteCalls).toEqual([{ projectId: 'alice/climate', namedFileIds: ['file-abc'] }]);
    expect(statusCode()).toBe(200);
  });

  it('returns 500 and does not delete the preview when project-content deletion fails', async () => {
    const { deps, projectDeleteCalls, previewDeleteCalls } = mockDeps({
      project: mockProject('alice/climate'),
      projectDeleteRejects: true,
    });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode, jsonBody } = mockResponse();

    await handler(mockRequest({ userId: 'alice' }), res);

    expect(projectDeleteCalls).toEqual([{ projectId: 'alice/climate', namedFileIds: ['file-abc'] }]);
    expect(previewDeleteCalls).toEqual([]);
    expect(statusCode()).toBe(500);
    expect(jsonBody()).toEqual({ error: 'unable to delete project' });
  });

  it('returns 404 when the project does not exist', async () => {
    const { deps, projectDeleteCalls, previewDeleteCalls } = mockDeps({ project: undefined });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode } = mockResponse();

    await handler(mockRequest({ userId: 'alice' }), res);

    expect(statusCode()).toBe(404);
    expect(projectDeleteCalls).toEqual([]);
    expect(previewDeleteCalls).toEqual([]);
  });

  it('returns 401 when the request is unauthenticated', async () => {
    const { deps, projectFindOne, projectDeleteCalls } = mockDeps({ project: mockProject('alice/climate') });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode } = mockResponse();

    await handler(mockRequest({}), res);

    expect(statusCode()).toBe(401);
    expect(projectFindOne).not.toHaveBeenCalled();
    expect(projectDeleteCalls).toEqual([]);
  });

  it('returns 401 without consulting the database when the auth user is not the URL owner', async () => {
    // No project-existence leak: a logged-in user must not learn whether
    // someone else's private project exists by observing 404 vs 401.
    const { deps, projectFindOne, projectDeleteCalls } = mockDeps({ project: mockProject('alice/climate') });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode } = mockResponse();

    await handler(mockRequest({ username: 'alice', projectName: 'climate', userId: 'bob' }), res);

    expect(statusCode()).toBe(401);
    expect(projectFindOne).not.toHaveBeenCalled();
    expect(projectDeleteCalls).toEqual([]);
  });

  it('returns 401 when the stored project owner differs from the authenticated user', async () => {
    // The URL username matches the auth user, but the project record's
    // ownerId says someone else owns it (legacy/inconsistent doc key).
    const { deps, projectDeleteCalls } = mockDeps({ project: mockProject('alice/climate', 'realowner') });
    const handler = createDeleteProjectHandler(deps);
    const { res, statusCode } = mockResponse();

    await handler(mockRequest({ username: 'alice', projectName: 'climate', userId: 'alice' }), res);

    expect(statusCode()).toBe(401);
    expect(projectDeleteCalls).toEqual([]);
  });
});
