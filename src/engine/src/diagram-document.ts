// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A project open for drawing and editing its diagrams, on the thread that
 * calls. Every call is synchronous: what a person's hand does to a diagram is
 * planned, drawn and landed here with no wait for the worker, which checks and
 * runs the model. The rules are the engine's (`simlin-edit`, `simlin-diagram`);
 * this only passes them along (`src/libsimlin/src/editing.rs`).
 *
 * The engine has to be loaded on this thread first, by `loadEngine` of this
 * module: a bundler can resolve `@simlin/engine/internal/wasm` to one copy for
 * this package and another for its users, and only one of them would be loaded.
 * A document and its drags hold engine memory until they are disposed of.
 */

import { getExports, getMemory } from '@simlin/engine/internal/wasm';

import {
  readAllErrorDetails,
  SimlinError,
  simlin_error_free,
  simlin_error_get_code,
  simlin_error_get_message,
} from './internal/error';
import { copyFromWasm, copyToWasm, free, malloc, stringToWasm } from './internal/memory';
import type { JsonProjectPatch } from './json-types';
import type { Scene, SceneElement } from './scene';

export { ensureInitialized as loadEngine, getPanicMessage } from '@simlin/engine/internal/wasm';
export { SimlinError };

export type HitPart = 'body' | 'arrowhead' | 'source' | 'label';
export type Tool = 'stock' | 'flow' | 'aux' | 'link' | 'module';
export type PointerKind = 'touch' | 'pencil' | 'mouse';

// By the engine's numbers: SimlinHitPart, SimlinTool less its None, and
// SimlinPointerKind (src/libsimlin/src/editing.rs).
const HIT_PARTS: readonly HitPart[] = ['body', 'arrowhead', 'source', 'label'];
const TOOLS: readonly Tool[] = ['stock', 'flow', 'aux', 'link', 'module'];
const POINTER_KINDS: readonly PointerKind[] = ['touch', 'pencil', 'mouse'];

export interface Hit {
  readonly uid: number;
  readonly part: HitPart;
}

/** A press on a diagram, in the model's coordinates. */
export interface Press {
  readonly x: number;
  readonly y: number;
  readonly hit: Hit | undefined;
  readonly tool: Tool | undefined;
  /** What was selected before it. */
  readonly selection: readonly number[];
  /** Whether it adds to the selection, or takes from it. */
  readonly toggle: boolean;
  readonly pointer: PointerKind;
  /** How far outside a drop target the pointer may be and still be on it. */
  readonly targetSlop: number;
}

/** What a finished gesture does. */
export interface Outcome {
  readonly commit: 'none' | 'select' | 'edit';
  readonly selection: readonly number[];
  /** An element the edit makes, whose name is to be asked for. */
  readonly handoff: number | null;
  /** Whether it opens the details of what it selects. */
  readonly details: boolean;
  /** The edit's name. */
  readonly label: string;
  /** The edit, when `commit` is `edit`. */
  readonly patch: JsonProjectPatch | null;
}

/** A drag at one place of the pointer. */
export interface Frame {
  readonly kind: string | null;
  readonly commit: 'none' | 'select' | 'edit';
  readonly selection: readonly number[];
  readonly target: { readonly uid: number; readonly valid: boolean } | null;
  /** Elements of the scene that are not drawn as they were, and what is drawn instead. */
  readonly hidden: readonly number[];
  readonly elements: readonly SceneElement[];
}

const PRESS_SIZE = 56;
// SimlinJsonFormat (src/libsimlin/src/ffi.rs)
const NATIVE_JSON = 0;
const decoder = new TextDecoder();

type Fn = (...args: number[]) => number;
const engine = (name: string): Fn => getExports()[name] as unknown as Fn;

/**
 * Runs an engine call that is handed three places to write to: a buffer's
 * address, its length, and an error, which is thrown.
 */
function withOutputs<T>(
  call: (buffer: number, length: number, error: number) => number,
  read: (result: number, at: number, length: number) => T,
): T {
  const outputs = malloc(12);
  try {
    const memory = () => new DataView(getMemory().buffer);
    for (const offset of [0, 4, 8]) {
      memory().setUint32(outputs + offset, 0, true);
    }
    const result = call(outputs, outputs + 4, outputs + 8);
    const error = memory().getUint32(outputs + 8, true);
    if (error !== 0) {
      const thrown = new SimlinError(
        simlin_error_get_message(error) ?? 'the engine refused',
        simlin_error_get_code(error),
        readAllErrorDetails(error),
      );
      simlin_error_free(error);
      throw thrown;
    }
    return read(result, memory().getUint32(outputs, true), memory().getUint32(outputs + 4, true));
  } finally {
    free(outputs);
  }
}

/** The text a call left in a buffer that is ours to free. */
function ownText(_result: number, at: number, length: number): string {
  try {
    return decoder.decode(new Uint8Array(getMemory().buffer, at, length));
  } finally {
    free(at);
  }
}

const ownJson = <T>(result: number, at: number, length: number): T => JSON.parse(ownText(result, at, length)) as T;

function withUids<T>(uids: readonly number[], call: (at: number, count: number) => T): T {
  const at = copyToWasm(new Uint8Array(Int32Array.from(uids).buffer));
  try {
    return call(at, uids.length);
  } finally {
    free(at);
  }
}

function withPress<T>(press: Press, call: (at: number) => T): T {
  return withUids(press.selection, (selection, count) => {
    const at = malloc(PRESS_SIZE);
    try {
      const memory = new DataView(getMemory().buffer, at, PRESS_SIZE);
      memory.setFloat64(0, press.x, true);
      memory.setFloat64(8, press.y, true);
      memory.setUint8(16, press.hit === undefined ? 0 : 1);
      memory.setInt32(20, press.hit?.uid ?? 0, true);
      memory.setInt32(24, press.hit === undefined ? 0 : HIT_PARTS.indexOf(press.hit.part), true);
      memory.setInt32(28, press.tool === undefined ? 0 : TOOLS.indexOf(press.tool) + 1, true);
      memory.setUint32(32, selection, true);
      memory.setUint32(36, count, true);
      memory.setUint8(40, press.toggle ? 1 : 0);
      memory.setInt32(44, POINTER_KINDS.indexOf(press.pointer), true);
      memory.setFloat64(48, press.targetSlop, true);
      return call(at);
    } finally {
      free(at);
    }
  });
}

/** A drag over the diagram as it was when the drag began. */
export class Drag {
  private gesture: number;

  /** @internal */
  constructor(gesture: number) {
    this.gesture = gesture;
  }

  /** The drag with the pointer at a place. */
  frame(x: number, y: number): Frame {
    return withOutputs(
      (buffer, length, error) => engine('simlin_gesture_frame')(this.gesture, x, y, buffer, length, error),
      // The gesture's own buffer, which its next call writes over.
      (_result, at, length) => JSON.parse(decoder.decode(new Uint8Array(getMemory().buffer, at, length))) as Frame,
    );
  }

  /** What letting go at a place does: what the frame there shows. */
  release(x: number, y: number): Outcome {
    return withOutputs(
      (buffer, length, error) => engine('simlin_gesture_commit')(this.gesture, x, y, buffer, length, error),
      ownJson<Outcome>,
    );
  }

  dispose(): void {
    engine('simlin_gesture_unref')(this.gesture);
    this.gesture = 0;
  }
}

export class DiagramDocument {
  private project: number;
  private readonly models = new Map<string, number>();
  /** The project with the library models it uses, once one of those was asked for, until it changes. */
  private library: DiagramDocument | undefined;

  private constructor(project: number) {
    this.project = project;
  }

  /** Opens a project as it is stored. */
  static open(data: Uint8Array): DiagramDocument {
    const at = copyToWasm(data);
    try {
      return new DiagramDocument(
        withOutputs(
          (_buffer, _length, error) => engine('simlin_project_open_protobuf')(at, data.length, error),
          (project) => project,
        ),
      );
    } finally {
      free(at);
    }
  }

  /** Another document with the same contents, for the price of a handle. */
  copy(): DiagramDocument {
    return withOutputs(
      (_buffer, _length, error) => {
        const name = stringToWasm('');
        try {
          return engine('simlin_project_new')(name, error);
        } finally {
          free(name);
        }
      },
      (project) => {
        const copy = new DiagramDocument(project);
        copy.replace(this);
        return copy;
      },
    );
  }

  /** Takes the contents of another document in place of its own. */
  replace(from: DiagramDocument): void {
    this.dropLibrary();
    withOutputs(
      (_buffer, _length, error) => engine('simlin_project_replace_contents')(this.project, from.project, error),
      () => undefined,
    );
  }

  /** The project as it is stored. */
  serialize(): Uint8Array {
    return withOutputs(
      (buffer, length, error) => engine('simlin_project_serialize_protobuf')(this.project, buffer, length, error),
      (_result, at, length) => {
        const data = copyFromWasm(at, length);
        free(at);
        return data;
      },
    );
  }

  /** A model's diagram. A model without one is laid out to be drawn, and cannot be edited. */
  scene(modelName: string): Scene {
    return this.rendered('simlin_project_render_scene', modelName, ownJson<Scene>);
  }

  /** The engine's own picture of the same, as an SVG document: what a file or paper gets. */
  svg(modelName: string): string {
    return this.rendered('simlin_project_render_svg', modelName, ownText);
  }

  private rendered<T>(call: string, modelName: string, read: (r: number, at: number, length: number) => T): T {
    const { project } = this.holding(modelName);
    const name = stringToWasm(modelName);
    try {
      return withOutputs((buffer, length, error) => engine(call)(project, name, buffer, length, error), read);
    } finally {
      free(name);
    }
  }

  /** What is within `reach` of a point of a model's diagram. */
  hitTest(modelName: string, x: number, y: number, reach: number): Hit | undefined {
    const model = this.model(modelName);
    const found = malloc(12);
    try {
      return withOutputs(
        (_buffer, _length, error) =>
          engine('simlin_model_hit_test')(model, x, y, reach, found, found + 4, found + 8, error),
        () => {
          const memory = new DataView(getMemory().buffer, found, 12);
          return memory.getUint8(0) === 0
            ? undefined
            : { uid: memory.getInt32(4, true), part: HIT_PARTS[memory.getInt32(8, true)] };
        },
      );
    } finally {
      free(found);
    }
  }

  /** What a press let go where it was does. */
  tap(modelName: string, press: Press): Outcome {
    const model = this.model(modelName);
    return withPress(press, (at) =>
      withOutputs(
        (buffer, length, error) => engine('simlin_model_plan_tap')(model, at, buffer, length, error),
        ownJson<Outcome>,
      ),
    );
  }

  /** The drag a press starts, or undefined when it starts none and is the host's: a finger on nothing. */
  drag(modelName: string, press: Press): Drag | undefined {
    const model = this.model(modelName);
    return withPress(press, (at) =>
      withOutputs(
        (_buffer, _length, error) => engine('simlin_gesture_begin')(model, at, error),
        (gesture) => (gesture === 0 ? undefined : new Drag(gesture)),
      ),
    );
  }

  /** The edit that deletes elements, and what cannot be without them. */
  planDelete(modelName: string, uids: readonly number[]): JsonProjectPatch {
    const model = this.model(modelName);
    return withUids(uids, (at, count) =>
      withOutputs(
        (buffer, length, error) => engine('simlin_model_plan_delete')(model, at, count, buffer, length, error),
        ownJson<JsonProjectPatch>,
      ),
    );
  }

  /** The edit that gives a variable another name, as it is to be stored. */
  planRename(modelName: string, from: string, to: string): JsonProjectPatch {
    const model = this.model(modelName);
    const names = [stringToWasm(from), stringToWasm(to)];
    try {
      return withOutputs(
        (buffer, length, error) => engine('simlin_model_plan_rename')(model, names[0], names[1], buffer, length, error),
        ownJson<JsonProjectPatch>,
      );
    } finally {
      names.forEach(free);
    }
  }

  /**
   * Lands an edit, whatever errors the model then has. One that does not apply
   * throws, and changes nothing.
   */
  apply(patch: JsonProjectPatch): void {
    this.dropLibrary();
    const data = new TextEncoder().encode(JSON.stringify(patch));
    const at = copyToWasm(data);
    try {
      withOutputs(
        // Every error allowed and none asked for, so the model is not compiled.
        (_buffer, _length, error) =>
          engine('simlin_project_apply_patch')(this.project, at, data.length, 0, 1, 0, error),
        () => undefined,
      );
    } finally {
      free(at);
    }
  }

  dispose(): void {
    this.dropLibrary();
    for (const model of this.models.values()) {
      engine('simlin_model_unref')(model);
    }
    this.models.clear();
    engine('simlin_project_unref')(this.project);
    this.project = 0;
  }

  private dropLibrary(): void {
    this.library?.dispose();
    this.library = undefined;
  }

  /**
   * The document that has a model: this one, or for a library model the project
   * uses, which is not stored with it, this one as the engine writes it out
   * with those. A library model is only looked at, so no edit is lost there.
   */
  private holding(modelName: string): DiagramDocument {
    try {
      this.ownModel(modelName);
      return this;
    } catch (e: unknown) {
      if (!(e instanceof SimlinError)) {
        throw e;
      }
    }
    this.library ??= withOutputs(
      (buffer, length, error) =>
        engine('simlin_project_serialize_json')(this.project, NATIVE_JSON, 1, buffer, length, error),
      (_result, at, length) => {
        try {
          return new DiagramDocument(
            withOutputs(
              (_buffer, _length, error) => engine('simlin_project_open_json')(at, length, NATIVE_JSON, error),
              (project) => project,
            ),
          );
        } finally {
          free(at);
        }
      },
    );
    // Throws when that has no such model either.
    this.library.ownModel(modelName);
    return this.library;
  }

  private model(modelName: string): number {
    return this.holding(modelName).ownModel(modelName);
  }

  private ownModel(modelName: string): number {
    const known = this.models.get(modelName);
    if (known !== undefined) {
      return known;
    }
    const name = stringToWasm(modelName);
    try {
      const model = withOutputs(
        (_buffer, _length, error) => engine('simlin_project_get_model')(this.project, name, error),
        (handle) => handle,
      );
      this.models.set(modelName, model);
      return model;
    } finally {
      free(name);
    }
  }
}
