// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { loadEngine } from '@simlin/engine/diagram-document';

import { SceneCanvas } from './SceneCanvas';
import { DiagramSession, type SessionHost } from './session';

/** A diagram opened for painting and editing: the session, and what mounts it. */
export interface OpenDiagram {
  readonly session: DiagramSession;
  readonly SceneCanvas: typeof SceneCanvas;
}

/**
 * Loads the engine on this thread and opens a project in it. This module is
 * imported when it is wanted (`import()`), since importing it is what loads the
 * engine beside the worker's. `project` is asked once the engine is there.
 */
export async function openDiagram(
  host: SessionHost,
  project: () => { readonly committed: Readonly<Uint8Array>; readonly modelName: string },
): Promise<OpenDiagram> {
  await loadEngine();
  const { committed, modelName } = project();
  return { session: new DiagramSession(host, committed, modelName), SceneCanvas };
}
