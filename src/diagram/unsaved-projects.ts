// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

// What of this page's projects the server does not have. It outlives the
// editors: a project that is left is saved while the person goes on elsewhere,
// and one that cannot be saved is kept here for them to go back to. While there
// is any, the browser asks before the page is closed, and never otherwise.
// Projects are told apart by their path in the API (projectApiPath).

import type { SaveErrorReason } from './hosted-web-editor-core';

/** A project that was left and could not be saved. */
export interface UnsavedProject {
  readonly path: string;
  readonly username: string;
  readonly projectName: string;
  readonly reason: SaveErrorReason;
  /** What was to be saved, over which version. Undefined if it never came to a save. */
  readonly work?: { readonly data: Readonly<Uint8Array>; readonly version: number };
}

const unsaved = new Set<string>();
const closing = new Map<string, Promise<void>>();
const kept = new Map<string, UnsavedProject>();
// What useSyncExternalStore is given: the same array until it changes.
let left: readonly UnsavedProject[] = [];
const listeners = new Set<() => void>();

function ask(e: BeforeUnloadEvent): void {
  e.preventDefault();
  // For browsers from before preventDefault was enough (Chrome 119).
  e.returnValue = true;
}

function changed(): void {
  left = [...kept.values()];
  if (unsaved.size > 0 || left.some(({ work }) => work !== undefined)) {
    window.addEventListener('beforeunload', ask);
  } else {
    window.removeEventListener('beforeunload', ask);
  }
  listeners.forEach((listener) => listener());
}

/** An editor has something to save, or has it saved. */
export function setUnsaved(path: string, is: boolean): void {
  if (is) {
    unsaved.add(path);
  } else {
    unsaved.delete(path);
  }
  changed();
}

/** A project was left. `closed` settles once it is saved, or gives what could not be. */
export function projectLeft(path: string, closed: Promise<UnsavedProject | undefined>): void {
  const done = closed.then((failed) => {
    if (closing.get(path) === done) {
      closing.delete(path);
    }
    unsaved.delete(path);
    if (failed !== undefined) {
      kept.set(path, failed);
    }
    changed();
  });
  closing.set(path, done);
}

/** Waits for a project that was left, or for all of them, to be saved or not. */
export async function whenClosed(path?: string): Promise<void> {
  await (path === undefined ? Promise.all(closing.values()) : closing.get(path));
}

/** Gives a project that could not be saved to an editor again, whose it is from now on. */
export function takeBack(path: string): UnsavedProject | undefined {
  const project = kept.get(path);
  if (project !== undefined) {
    kept.delete(path);
    changed();
  }
  return project;
}

/** Lets go of what is not saved, because the person said so. */
export function discard(path: string): void {
  unsaved.delete(path);
  kept.delete(path);
  changed();
}

export function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The projects that were left and could not be saved. */
export function leftUnsaved(): readonly UnsavedProject[] {
  return left;
}
