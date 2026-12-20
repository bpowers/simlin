// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

// What of this page's projects the server does not have. It outlives the
// editors: a project that is left is saved while the person goes on elsewhere,
// and one that cannot be saved is kept here for them to go back to. While there
// is any, the browser asks before the page is closed, and never otherwise.
// Projects are told apart by their path in the API (projectApiPath).

import type { ModelFileExtension } from '@simlin/core/model-file';

import type { SaveErrorReason } from './hosted-web-editor-core';
import type { ServerCopy } from './project-saver';

export interface ProjectName {
  readonly path: string;
  readonly username: string;
  readonly projectName: string;
}

/** A project that was left and could not be saved. */
export interface KeptProject extends ProjectName {
  readonly reason: SaveErrorReason;
  /**
   * What was to be saved, over which version, and what the server is known to
   * have, the kind of file the project was imported from among it. Undefined if
   * it never came to a save.
   */
  readonly work?: {
    readonly data: Readonly<Uint8Array>;
    readonly version: number;
    readonly serverCopy: ServerCopy;
    readonly importedAs?: ModelFileExtension;
  };
}

/** The projects that were left and are not saved. */
export interface NotSaved {
  /** On their way to the server. */
  readonly saving: readonly ProjectName[];
  /** Those that could not be. */
  readonly kept: readonly KeptProject[];
}

const unsaved = new Map<string, ProjectName>();
const closing = new Map<string, Promise<void>>();
const kept = new Map<string, KeptProject>();
// What useSyncExternalStore is given: the same object until it changes.
let left: NotSaved = { saving: [], kept: [] };
const listeners = new Set<() => void>();

function ask(e: BeforeUnloadEvent): void {
  e.preventDefault();
  // For browsers from before preventDefault was enough (Chrome 119).
  e.returnValue = true;
}

function changed(): void {
  left = { saving: [...unsaved.values()].filter(({ path }) => closing.has(path)), kept: [...kept.values()] };
  if (unsaved.size > 0 || left.kept.some(({ work }) => work !== undefined)) {
    window.addEventListener('beforeunload', ask);
  } else {
    window.removeEventListener('beforeunload', ask);
  }
  listeners.forEach((listener) => listener());
}

/** An editor has something to save, or has it saved. */
export function setUnsaved(project: ProjectName, is: boolean): void {
  if (is) {
    unsaved.set(project.path, project);
  } else {
    unsaved.delete(project.path);
  }
  changed();
}

/** A project was left. `closed` settles once it is saved, or gives what could not be. */
export function projectLeft({ path }: ProjectName, closed: Promise<KeptProject | undefined>): void {
  const done = closed.then((failed) => {
    if (closing.get(path) === done) {
      closing.delete(path);
    }
    // Unless the person let go of it meanwhile.
    if (failed !== undefined && unsaved.has(path)) {
      kept.set(path, failed);
    }
    unsaved.delete(path);
    changed();
  });
  closing.set(path, done);
  changed();
}

/** Waits for a project that was left to be saved, or not. */
export async function whenClosed(path: string): Promise<void> {
  await closing.get(path);
}

/** Gives a project that could not be saved to an editor again, whose it is from now on. */
export function takeBack(path: string): KeptProject | undefined {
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

/** The projects that were left and that the server does not have as they were. */
export function notSaved(): NotSaved {
  return left;
}
