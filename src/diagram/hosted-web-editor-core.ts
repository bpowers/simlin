// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Functional core for HostedWebEditor's project HTTP operations: load, save, and
// delete. Each function is framework-free (no React) and calls the global `fetch`
// directly. Tests stub `globalThis.fetch` rather than injecting it: the native
// `fetch` throws "Illegal invocation" when called as a method of any object other
// than the global (`endpoint.fetch(...)` rebinds `this` to `endpoint`), so the
// dependency-injection variant worked under test mocks but broke in real browsers.
// The component shell in HostedWebEditor.tsx maps these results onto React state
// and the window navigation.

import { fromUint8Array, toUint8Array } from '@simlin/core/base64';
import { isModelFileExtension, type ModelFileExtension } from '@simlin/core/model-file';

import type { ProtobufProjectData } from './Editor';

export interface ProjectEndpoint {
  base: string;
  username: string;
  projectName: string;
}

// Failure classification for loadProject(), mirroring saveProject's. It must
// match what the server actually answers (src/server/api.ts, GET
// /projects/:username/:projectName): a private project fetched without a live
// owner session is a 401 -- the deep-link-before-session-restore race of issue
// #933, which the shell recovers from by retrying when its host's auth identity
// improves -- while a nonexistent user or file is a 404, which no amount of
// signing in can fix. 403 is grouped with 401 for symmetry with SaveErrorReason.
export type LoadErrorReason = 'unauthorized' | 'other';

function classifyLoadStatus(status: number): LoadErrorReason {
  if (status === 401 || status === 403) {
    return 'unauthorized';
  }
  return 'other';
}

// The result of loadProject(). loadProject never rejects: a network error, a
// non-JSON body, or a response missing pb/version is reported as an `error`
// result so the caller can surface it without an unhandled rejection (which used
// to leave the editor permanently blank).
export type LoadResult =
  | {
      kind: 'loaded';
      projectBinary: Readonly<Uint8Array>;
      projectVersion: number;
      // The kind of file it was imported from, where the server has that.
      importedAs: ModelFileExtension | undefined;
    }
  | { kind: 'error'; reason: LoadErrorReason; message: string };

export function projectApiPath(endpoint: ProjectEndpoint): string {
  return `${endpoint.base}/api/projects/${endpoint.username}/${endpoint.projectName}`;
}

export async function loadProject(endpoint: ProjectEndpoint): Promise<LoadResult> {
  const apiPath = projectApiPath(endpoint);
  try {
    const response = await fetch(apiPath);
    if (response.status >= 400) {
      return { kind: 'error', reason: classifyLoadStatus(response.status), message: `unable to load ${apiPath}` };
    }

    const projectResponse = (await response.json()) as {
      pb?: unknown;
      version?: unknown;
      originalExtension?: unknown;
    };
    if (typeof projectResponse?.pb !== 'string' || typeof projectResponse?.version !== 'number') {
      return { kind: 'error', reason: 'other', message: `malformed project response from ${apiPath}` };
    }

    const { version, originalExtension } = projectResponse;
    return {
      kind: 'loaded',
      projectBinary: toUint8Array(projectResponse.pb),
      projectVersion: version,
      importedAs: isModelFileExtension(originalExtension) ? originalExtension : undefined,
    };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return { kind: 'error', reason: 'other', message: `unable to load ${apiPath}: ${msg}` };
  }
}

/**
 * The file that a project was imported from, byte for byte. The server gives it
 * to the project's owner alone. Rejects with what to tell the person.
 */
export async function loadImportedFile(endpoint: ProjectEndpoint): Promise<Uint8Array> {
  let status = 0;
  try {
    const response = await fetch(`${projectApiPath(endpoint)}/original`);
    status = response.status;
    if (response.ok) {
      return new Uint8Array(await response.arrayBuffer());
    }
  } catch {
    // no connection
  }
  throw new Error(
    classifyLoadStatus(status) === 'unauthorized'
      ? 'Your session expired. Sign in again in a new tab, and then download.'
      : "We couldn't get the file you imported. Try again, or download a new XMILE file.",
  );
}

// Failure classification for saveProject(), so the shell can offer the right
// recovery: `conflict` (409 -- the server's currVersion check failed because the
// project changed in another tab/session), `unauthorized` (401/403 -- an
// expired/cleared session; see src/server/authz.ts), `too-large` (413 -- the
// project does not fit where the server keeps it, or in a request), `lost` (no
// answer that says whether it was saved: a network failure, a malformed body),
// and `other` (every other status). The next edit retries the last three: it may
// be the one that makes the project small enough. ProjectSaver looks at what the
// server has, and says `lost` only when it cannot find out.
export type SaveErrorReason = 'conflict' | 'unauthorized' | 'too-large' | 'lost' | 'other';

// The result of saveProject(). Like loadProject, saveProject never rejects: the
// save queue treats a resolved-undefined as "failed, retry with the next edit",
// but a rejection escaped before the failure was recorded anywhere (issue #928)
// -- a non-JSON error body (proxy HTML page, empty 502) made the unguarded
// response.json() throw out of the non-2xx branch, and a malformed 2xx body
// threw out of the success branch.
export type SaveResult =
  { kind: 'saved'; version: number } | { kind: 'error'; reason: SaveErrorReason; message: string };

function classifySaveStatus(status: number): SaveErrorReason {
  if (status === 409) {
    return 'conflict';
  }
  if (status === 401 || status === 403) {
    return 'unauthorized';
  }
  if (status === 413) {
    return 'too-large';
  }
  return 'other';
}

// How much the browser takes, at a time, of requests that go on when their page
// is closed. It refuses more (https://fetch.spec.whatwg.org/, HTTP-network-or-
// cache fetch: "64 kibibytes").
const MaxKeepAliveBytes = 64 * 1024;
let keepAliveBytes = 0;

export async function saveProject(
  endpoint: ProjectEndpoint,
  project: ProtobufProjectData,
  currVersion: number,
): Promise<SaveResult> {
  const apiPath = projectApiPath(endpoint);
  try {
    const bodyContents = {
      currVersion,
      projectPB: fromUint8Array(project.data as Uint8Array),
    };

    // A save that is on its way when the page is closed still arrives, if it is
    // small enough. The body is ASCII, so its length is its size.
    const body = JSON.stringify(bodyContents);
    const keepalive = keepAliveBytes + body.length <= MaxKeepAliveBytes;
    const held = keepalive ? body.length : 0;
    keepAliveBytes += held;
    const response = await fetch(apiPath, {
      credentials: 'same-origin',
      method: 'POST',
      cache: 'no-cache',
      headers: {
        'Content-Type': 'application/json',
      },
      body,
      keepalive,
    }).finally(() => {
      keepAliveBytes -= held;
    });

    const status = response.status;
    if (!(status >= 200 && status < 400)) {
      // The error body is best-effort: a proxy or load balancer can answer with
      // HTML or an empty body, so a JSON parse failure keeps the status-bearing
      // fallback instead of escaping as a rejection.
      let message = `HTTP ${status} while saving`;
      try {
        const body = (await response.json()) as { error?: unknown };
        if (typeof body?.error === 'string' && body.error !== '') {
          message = body.error;
        }
      } catch {
        // keep the status-bearing fallback
      }
      return { kind: 'error', reason: classifySaveStatus(status), message };
    }

    const projectResponse = (await response.json()) as { version?: unknown };
    if (typeof projectResponse?.version !== 'number') {
      return { kind: 'error', reason: 'lost', message: `malformed save response from ${apiPath}` };
    }
    return { kind: 'saved', version: projectResponse.version };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return { kind: 'error', reason: 'lost', message: `unable to save ${apiPath}: ${msg}` };
  }
}

// Issues the DELETE and returns the URL the caller should navigate to on
// success. On any non-2xx/3xx response it throws with the server-provided message
// (or a status-bearing fallback) so the in-editor confirmation dialog can surface
// it and stay open for a retry.
export async function deleteProject(endpoint: ProjectEndpoint): Promise<string> {
  const apiPath = projectApiPath(endpoint);
  const response = await fetch(apiPath, {
    credentials: 'same-origin',
    method: 'DELETE',
    cache: 'no-cache',
  });

  const status = response.status;
  if (!(status >= 200 && status < 400)) {
    let errorMsg = `HTTP ${status} while deleting project`;
    try {
      const body = await response.json();
      if (body && typeof body.error === 'string') {
        errorMsg = body.error as string;
      }
    } catch {
      // keep the status-bearing fallback
    }
    throw new Error(errorMsg);
  }

  // The project list lives at the base root; navigating there refetches without
  // the just-deleted project.
  return `${endpoint.base}/`;
}

// Full-page navigation to `url`. This is the one DOM side effect of the delete
// flow; it lives here (rather than inline in the shell) as a named, mockable
// seam so a test can observe the post-delete navigation without driving a real
// page transition (jsdom's window.location.assign is non-configurable and cannot
// be spied directly). The shell calls it through the module namespace so a spy
// installed on this export is observed.
export function redirectToHome(url: string): void {
  window.location.assign(url);
}

// Full-page reload, the recovery for a version conflict: it discards the
// in-memory edits and picks up the server's newer version. A seam for the same
// reason as redirectToHome (jsdom's window.location.reload is unimplemented and
// non-spyable); the shell calls it through the module namespace.
export function reloadPage(): void {
  window.location.reload();
}

// Opens the app's sign-in page (the app root renders Login when the session is
// dead) in a NEW tab: a same-tab navigation would unload the editor and destroy
// the unsaved in-memory work the user is trying to rescue. After signing in
// there, this tab's same-origin session cookie is fresh again and the next
// edit's autosave succeeds.
export function openSignInPage(url: string): void {
  window.open(url, '_blank', 'noopener');
}
