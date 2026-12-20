// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The diagram editor, to be imported beside the page (`import()`): what it needs
 * of the engine comes with it, and is loaded on this thread.
 */

import { ready } from '@simlin/engine';
import { loadEngine as loadOnThisThread } from '@simlin/engine/diagram-document';

import { SceneCanvas } from './SceneCanvas';
import { DiagramSession, type SessionHost } from './session';

/**
 * Loads the engine on this thread, once the worker has its own: of two streams
 * of one wasm file at once, the browser can abort one.
 */
export async function loadEngine(): Promise<void> {
  await ready();
  await loadOnThisThread();
}

/** A diagram opened for painting and editing: the session, and what mounts it. */
export interface OpenDiagram {
  readonly session: DiagramSession;
  readonly SceneCanvas: typeof SceneCanvas;
}

/** Opens a project, with the engine loaded. */
export function openDiagram(host: SessionHost, committed: Readonly<Uint8Array>, modelName: string): OpenDiagram {
  return { session: new DiagramSession(host, committed, modelName), SceneCanvas };
}
