// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

import { uint8ArraysEqual } from '@simlin/core/common';
import type { JsonProjectPatch } from '@simlin/engine';
import {
  DiagramDocument,
  getPanicMessage,
  SimlinError,
  type Drag,
  type Frame,
  type Hit,
  type Outcome,
  type Press,
} from '@simlin/engine/diagram-document';
import { SimlinErrorCode } from '@simlin/engine/internal/types';

import { sanitizeLabelInput, storedName } from '../drawing/common';
import { Picture } from './picture';

export interface SessionHost {
  /** Queues an edit of the project, and says whether it landed. */
  readonly submit: (edit: {
    readonly label: string;
    readonly modelName: string;
    readonly patch: JsonProjectPatch;
  }) => Promise<boolean>;
  /** Something a person has to be told. */
  readonly onError: (message: string) => void;
  /** The engine cannot draw the project on this thread, so another canvas has to. */
  readonly onLost: () => void;
}

/**
 * How what is drawn changed: by an edit made here; by the project being
 * `replaced`, so that a gesture under way was planned on what is gone; or by
 * another model being shown.
 */
export type SessionChange = 'edited' | 'replaced' | 'moved';

/** Why an edit did not land in the copy. A breakdown has no reason, and was told of when it happened. */
interface Refusal {
  readonly reason?: string;
  readonly duplicate?: boolean;
}

/** A new element that waits for its first name before it is sent. */
interface Unnamed {
  readonly uid: number;
  readonly label: string;
  readonly patch: JsonProjectPatch;
  readonly before: DiagramDocument;
}

/**
 * The copy of a project that a person's hand edits, and the picture of the
 * model that is shown of it.
 *
 * An edit lands here at once and goes to the controller as the patch it is,
 * which the engine in the worker applies to the project itself. The two copies
 * are the same engine given the same edits, so they agree when nothing is under
 * way; `follow` holds them to it. Whatever they differ by then (an edit that was
 * refused, an undo, an equation typed in a panel) is settled by taking the
 * controller's.
 *
 * A new element is drawn at once and sent with its first name, so that making
 * one is a single step of undo, and giving up its name leaves no trace.
 */
export class DiagramSession {
  readonly picture = new Picture();
  /** Called when what is drawn has changed. */
  onChange: (change: SessionChange) => void = () => {};

  private readonly host: SessionHost;
  private document: DiagramDocument;
  /** The project with the library models it uses, while one of those is shown. */
  private library: DiagramDocument | undefined;
  private modelName: string;
  private committed: Readonly<Uint8Array>;
  /** Whether the copy is known to be what `committed` holds. */
  private inStep = true;
  private underWay = 0;
  private unnamed: Unnamed | undefined;
  private drag: Drag | undefined;
  private disposed = false;

  constructor(host: SessionHost, committed: Readonly<Uint8Array>, modelName: string) {
    this.host = host;
    this.committed = committed;
    this.modelName = modelName;
    this.document = DiagramDocument.open(committed as Uint8Array);
    this.redraw();
  }

  // --- what is shown

  /** Follows the controller: what its project holds, and which model it shows. */
  follow(committed: Readonly<Uint8Array>, modelName: string): void {
    const moved = modelName !== this.modelName;
    if (moved) {
      this.drop();
      this.cancelName();
      this.modelName = modelName;
    }
    if (committed !== this.committed) {
      this.committed = committed;
      this.inStep = false;
      this.catchUp();
    }
    if (moved) {
      this.attempt(() => this.redraw());
      this.onChange('moved');
    }
  }

  private shown(): DiagramDocument {
    return this.library ?? this.document;
  }

  private redraw(): void {
    this.library?.dispose();
    this.library = this.document.holds(this.modelName) ? undefined : this.document.withLibrary();
    this.picture.replace(this.shown().scene(this.modelName));
  }

  // --- gestures

  hitTest(x: number, y: number, reach: number): Hit | undefined {
    return this.attempt(() => this.shown().hitTest(this.modelName, x, y, reach));
  }

  /** A press let go where it was. What it does is done; what it selects is the caller's to pass on. */
  tap(press: Press): Outcome | undefined {
    const outcome = this.attempt(() => this.shown().tap(this.modelName, press));
    this.settle(outcome);
    return outcome;
  }

  /** Whether a press starts a drag that `move` and `release` go on with. */
  begin(press: Press): boolean {
    this.drop();
    this.drag = this.attempt(() => this.shown().drag(this.modelName, press));
    return this.drag !== undefined;
  }

  /** What the drag is with the pointer at a place, without showing it. */
  peek(x: number, y: number): Frame | undefined {
    const { drag } = this;
    return drag && this.attempt(() => drag.frame(x, y));
  }

  /** Shows the drag with the pointer at a place. */
  move(x: number, y: number): Frame | undefined {
    const frame = this.peek(x, y);
    if (frame !== undefined) {
      this.picture.show(frame);
    }
    return frame;
  }

  release(x: number, y: number): Outcome | undefined {
    const { drag } = this;
    // The frame here is what the picture keeps, so it is drawn even when the
    // last move was somewhere else.
    const outcome = this.move(x, y) && drag && this.attempt(() => drag.release(x, y));
    if (outcome === undefined || outcome.commit !== 'edit') {
      this.drop();
    } else {
      this.settle(outcome, true);
      this.endDrag();
    }
    return outcome;
  }

  /** Gives up the drag, and draws the diagram without it. */
  drop(): void {
    this.endDrag();
    this.picture.clear();
  }

  private endDrag(): void {
    const { drag } = this;
    this.drag = undefined;
    if (drag !== undefined) {
      this.attempt(() => drag.dispose());
    }
  }

  // --- edits

  private settle(outcome: Outcome | undefined, drawn = false): void {
    if (outcome?.commit !== 'edit' || outcome.patch === null) {
      return;
    }
    const { patch, label, handoff } = outcome;
    const before = handoff === null ? undefined : this.attempt(() => this.document.copy());
    if (!this.landOrSay(patch, drawn)) {
      before?.dispose();
    } else if (handoff !== null && before !== undefined) {
      this.unnamed = { uid: handoff, label, patch, before };
    } else {
      this.submit(label, patch);
    }
  }

  delete(uids: readonly number[]): void {
    if (this.drag !== undefined) {
      this.drop();
      this.onChange('replaced');
    }
    const patch = this.attempt(() => this.document.planDelete(this.modelName, uids));
    if (patch !== undefined && this.landOrSay(patch)) {
      this.submit('delete', patch);
    }
  }

  /** Lands an edit, or puts the diagram back and tells the person why not. */
  private landOrSay(patch: JsonProjectPatch, drawn = false): boolean {
    const refusal = this.land(patch, drawn);
    if (refusal !== undefined) {
      this.picture.clear();
      if (refusal.reason !== undefined) {
        this.host.onError(refusal.reason);
      }
    }
    return refusal === undefined;
  }

  /** The new element that waits for its first name. */
  get waiting(): number | undefined {
    return this.unnamed?.uid;
  }

  /** The text of an element's label, as it is opened for editing. */
  nameOf(uid: number): string | undefined {
    return this.picture
      .get(uid)
      ?.label?.lines.map(({ text }) => text)
      .join('\n');
  }

  /**
   * Gives an element the name a person typed. Returns why it cannot have it,
   * and then nothing has changed. An empty name gives up, as `cancelName` does,
   * and one that is as it was changes nothing.
   */
  name(uid: number, typed: string): string | undefined {
    const { unnamed } = this;
    const name = sanitizeLabelInput(typed);
    const before = this.nameOf(uid);
    const ident = this.picture.get(uid)?.ident ?? undefined;
    if (before === undefined || ident === undefined) {
      return undefined;
    }
    if (name === '') {
      this.cancelName();
      return undefined;
    }
    let rename: JsonProjectPatch | undefined;
    if (name !== sanitizeLabelInput(before)) {
      rename = this.attempt(() => this.document.planRename(this.modelName, ident, storedName(name)));
      const refusal = rename && this.land(rename);
      if (refusal !== undefined) {
        return refusal.duplicate
          ? `A variable named '${name}' already exists`
          : (refusal.reason ?? 'The name could not be given');
      }
    }
    if (unnamed !== undefined && this.unnamed === unnamed) {
      this.unnamed = undefined;
      unnamed.before.dispose();
      this.submit(unnamed.label, rename === undefined ? unnamed.patch : followedBy(unnamed.patch, rename));
    } else if (rename !== undefined) {
      this.submit('rename', rename);
    }
    return undefined;
  }

  /** Closes a name without changing it. A new element's first name takes the element with it. */
  cancelName(): void {
    const { unnamed } = this;
    if (unnamed === undefined) {
      return;
    }
    this.unnamed = undefined;
    this.attempt(() => {
      this.document.replace(unnamed.before);
      unnamed.before.dispose();
      this.redraw();
    });
    this.catchUp();
    this.onChange('edited');
  }

  /**
   * Applies an edit to the copy and draws it. An edit the engine refuses
   * changes nothing, and is returned.
   */
  private land(patch: JsonProjectPatch, drawn = false): Refusal | undefined {
    let refusal: Refusal | undefined;
    const landed = this.attempt(() => {
      try {
        this.document.apply(patch);
      } catch (e: unknown) {
        if (!(e instanceof SimlinError)) {
          throw e;
        }
        refusal = { reason: e.message, duplicate: e.code === SimlinErrorCode.DuplicateVariable };
        return true;
      }
      this.inStep = false;
      if (drawn) {
        this.picture.keep();
      } else {
        this.redraw();
      }
      return true;
    });
    this.onChange('edited');
    return refusal ?? (landed ? undefined : {});
  }

  private submit(label: string, patch: JsonProjectPatch): void {
    this.underWay++;
    void this.host.submit({ label, modelName: this.modelName, patch }).then((landed) => {
      this.underWay--;
      if (!landed && this.unnamed !== undefined) {
        // It was made on top of what the project does not have.
        this.unnamed.before.dispose();
        this.unnamed = undefined;
      }
      this.catchUp();
    });
  }

  // --- staying in step

  /** Takes the controller's project where the copy differs from it, once no edit is under way. */
  private catchUp(): void {
    if (this.inStep || this.disposed || this.underWay > 0 || this.unnamed !== undefined) {
      return;
    }
    this.attempt(() => {
      if (!uint8ArraysEqual(this.document.serialize(), this.committed as Uint8Array)) {
        const before = JSON.stringify(this.picture.kept());
        this.document.dispose();
        this.document = DiagramDocument.open(this.committed as Uint8Array);
        const scene = this.document.holds(this.modelName) ? this.document.scene(this.modelName) : undefined;
        // A window that was stored, or an equation, changes nothing that is
        // drawn, and a drag under way goes on.
        if (scene === undefined || JSON.stringify(scene.elements) !== before) {
          this.drop();
          this.redraw();
          this.onChange('replaced');
        }
      }
      this.inStep = true;
    });
  }

  // --- the engine breaking down

  /**
   * Runs an engine call. An error is an answer: nothing happened. A call that
   * breaks down (a panic, no more memory) leaves the copy unusable, so it is
   * opened again from what the controller has: edits on their way are still the
   * controller's to land, and show again once they have. Not being able to
   * open and draw it is the end of it on this thread.
   */
  private attempt<T>(call: () => T): T | undefined {
    if (this.disposed) {
      return undefined;
    }
    try {
      return call();
    } catch (e: unknown) {
      console.error('the diagram engine failed:', e, getPanicMessage() ?? '');
      if (e instanceof SimlinError) {
        return undefined;
      }
    }
    try {
      // What the broken copy holds is not given back: releasing it could break
      // down as well.
      this.drag = undefined;
      this.unnamed = undefined;
      this.library = undefined;
      this.document = DiagramDocument.open(this.committed as Uint8Array);
      this.inStep = true;
      this.redraw();
      this.host.onError('Something went wrong in the diagram, and your last change may not have been made');
      this.onChange('replaced');
    } catch (e: unknown) {
      console.error('the diagram could not be opened again:', e);
      this.disposed = true;
      this.host.onLost();
    }
    return undefined;
  }

  dispose(): void {
    if (this.disposed) {
      return;
    }
    this.drop();
    this.attempt(() => {
      this.unnamed?.before.dispose();
      this.library?.dispose();
      this.document.dispose();
    });
    this.disposed = true;
  }
}

/** One edit that is two, the second made on the first. */
function followedBy(first: JsonProjectPatch, second: JsonProjectPatch): JsonProjectPatch {
  return { models: [...(first.models ?? []), ...(second.models ?? [])] };
}
