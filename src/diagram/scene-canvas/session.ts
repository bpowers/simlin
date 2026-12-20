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
  /** `unsent` may not be what it was. */
  readonly onUnsent: () => void;
  /** The engine cannot draw the project on this thread, so another canvas has to. */
  readonly onLost: () => void;
}

/**
 * What changed: what is drawn, by an edit made here; the project, `replaced` or
 * with another model shown, so that a gesture under way was planned on what is
 * gone; or the name being typed.
 */
export type SessionChange = 'edited' | 'replaced' | 'named';

/** A name being typed. */
export interface Naming {
  readonly uid: number;
  readonly text: string;
  /** Why it was refused as it was last given. */
  readonly error: string | undefined;
}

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
 * are the same engine given the same edits, so they agree when nothing is on its
 * way; `follow` holds them to it. Whatever they differ by then (an edit that was
 * refused, an undo, an equation typed in a panel) is settled by taking the
 * controller's. A copy is only ever opened then: one that lacks an edit on its
 * way would make the next one on top of it.
 *
 * A new element is drawn at once and sent with its first name, so that making
 * one is a single step of undo, and giving up its name leaves no trace.
 */
export class DiagramSession {
  readonly picture = new Picture();
  /** Called when something of it has changed. */
  onChange: (change: SessionChange) => void = () => {};

  private readonly host: SessionHost;
  /** Undefined after the engine broke down, until the project can be opened again. */
  private document: DiagramDocument | undefined;
  private modelName: string;
  private committed: Readonly<Uint8Array>;
  /** Whether the copy is known to be what `committed` holds. */
  private inStep = true;
  /** Whether the controller has edits that `committed` does not hold yet. */
  private editsQueued = false;
  private unnamed: Unnamed | undefined;
  private typing: Naming | undefined;
  /** How many edits were sent. */
  private sent = 0;
  private drag: Drag | undefined;
  private disposed = false;

  /** Opens a project that no edit is on its way to. */
  constructor(host: SessionHost, committed: Readonly<Uint8Array>, modelName: string) {
    this.host = host;
    this.committed = committed;
    this.modelName = modelName;
    this.open();
  }

  private open(): void {
    this.document = DiagramDocument.open(this.committed as Uint8Array);
    this.redraw(this.document);
  }

  private changed(change: SessionChange): void {
    this.onChange(change);
    this.host.onUnsent();
  }

  /** Whether there is work here that no edit was sent with: a new element that waits for its first name, or a name that differs. */
  get unsent(): boolean {
    const { typing } = this;
    return (
      this.unnamed !== undefined ||
      (typing !== undefined && sanitizeLabelInput(typing.text) !== sanitizeLabelInput(this.nameOf(typing.uid) ?? ''))
    );
  }

  // --- what is shown

  /** Follows the controller: what its project holds, which model it shows, and whether edits are on their way. */
  follow(committed: Readonly<Uint8Array>, modelName: string, editsQueued: boolean): void {
    this.editsQueued = editsQueued;
    const moved = modelName !== this.modelName;
    if (moved) {
      this.drop();
      this.cancelName();
      this.modelName = modelName;
    }
    if (committed !== this.committed) {
      this.committed = committed;
      this.inStep = false;
    }
    if (this.document === undefined) {
      this.reopen();
    } else {
      this.catchUp();
    }
    if (moved) {
      this.attempt((document) => this.redraw(document));
      this.changed('replaced');
    }
  }

  private redraw(document: DiagramDocument): void {
    this.picture.replace(document.scene(this.modelName));
  }

  /** The engine's own picture of the diagram, as an SVG document. */
  svg(): string | undefined {
    return this.attempt((document) => document.svg(this.modelName));
  }

  // --- gestures

  /** What a press at a point is on. */
  hitTest(x: number, y: number, reach: number): Hit | undefined {
    const hit = this.attempt((document) => document.hitTest(this.modelName, x, y, reach));
    // The engine would have a group taken by its outline. On the web a group is
    // drawn and is nothing to a press, on either canvas.
    return hit !== undefined && this.picture.get(hit.uid)?.kind === 'group' ? undefined : hit;
  }

  /** A press let go where it was. What it does is done; what it selects is the caller's to pass on. */
  tap(press: Press): Outcome | undefined {
    const outcome = this.attempt((document) => document.tap(this.modelName, press));
    this.settle(outcome);
    return outcome;
  }

  /** Whether a press starts a drag that `move` and `release` go on with. */
  begin(press: Press): boolean {
    this.drop();
    this.drag = this.attempt((document) => document.drag(this.modelName, press));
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
    const before = handoff === null ? undefined : this.attempt((document) => document.copy());
    if (!this.landOrSay(patch, drawn)) {
      before?.dispose();
    } else if (handoff !== null && before !== undefined) {
      this.unnamed = { uid: handoff, label, patch, before };
      this.openName(handoff);
    } else {
      this.submit(label, patch);
    }
  }

  delete(uids: readonly number[]): void {
    this.leaveName();
    if (this.drag !== undefined) {
      this.drop();
      this.changed('replaced');
    }
    const patch = this.attempt((document) => document.planDelete(this.modelName, uids));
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

  // --- names

  get naming(): Naming | undefined {
    return this.typing;
  }

  openName(uid: number): void {
    const text = this.nameOf(uid);
    this.typing = text === undefined ? undefined : { uid, text, error: undefined };
    this.changed('named');
  }

  typeName(text: string): void {
    if (this.typing !== undefined) {
      this.typing = { uid: this.typing.uid, text, error: undefined };
      this.changed('named');
    }
  }

  /** Gives the name as it is typed, if one is. One that is refused stays open, and says why; then this is false. */
  finishName(): boolean {
    const { typing } = this;
    const error = typing && this.name(typing.uid, typing.text);
    if (typing !== undefined && error !== undefined) {
      this.typing = { ...typing, error };
      this.changed('named');
    }
    return error === undefined;
  }

  /**
   * Finishes the name because something else is about to be done, an undo
   * included, that would otherwise be done without it. One that is refused is
   * let go, and its element keeps the name it was drawn with. Returns whether
   * that sent an edit.
   */
  leaveName(): boolean {
    const { sent, typing } = this;
    if (typing !== undefined && !this.finishName()) {
      this.name(typing.uid, this.nameOf(typing.uid) ?? '');
    }
    return this.sent > sent;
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
      this.closeName();
      return undefined;
    }
    if (name === '') {
      this.cancelName();
      return undefined;
    }
    let rename: JsonProjectPatch | undefined;
    if (name !== sanitizeLabelInput(before)) {
      rename = this.attempt((document) => document.planRename(this.modelName, ident, storedName(name)));
      const refusal = rename && this.land(rename);
      if (refusal !== undefined) {
        return refusal.duplicate
          ? `A variable named '${name}' already exists`
          : (refusal.reason ?? 'The name could not be given');
      }
    }
    this.closeName();
    if (unnamed !== undefined && this.unnamed === unnamed) {
      this.unnamed = undefined;
      unnamed.before.dispose();
      this.submit(unnamed.label, rename === undefined ? unnamed.patch : followedBy(unnamed.patch, rename));
    } else if (rename !== undefined) {
      this.submit('rename', rename);
    }
    return undefined;
  }

  private closeName(): void {
    if (this.typing !== undefined) {
      this.typing = undefined;
      this.changed('named');
    }
  }

  /** Closes a name without changing it. A new element's first name takes the element with it. */
  cancelName(): void {
    const { unnamed } = this;
    this.closeName();
    if (unnamed === undefined) {
      return;
    }
    this.unnamed = undefined;
    this.attempt((document) => {
      document.replace(unnamed.before);
      unnamed.before.dispose();
      this.redraw(document);
    });
    this.catchUp();
    this.changed('edited');
  }

  /**
   * Applies an edit to the copy and draws it. An edit the engine refuses
   * changes nothing, and is returned.
   */
  private land(patch: JsonProjectPatch, drawn = false): Refusal | undefined {
    let refusal: Refusal | undefined;
    const landed = this.attempt((document) => {
      try {
        document.apply(patch);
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
        this.redraw(document);
      }
      return true;
    });
    this.changed('edited');
    return refusal ?? (landed ? undefined : {});
  }

  private submit(label: string, patch: JsonProjectPatch): void {
    this.sent++;
    void this.host.submit({ label, modelName: this.modelName, patch }).then((landed) => {
      if (!landed && this.unnamed !== undefined) {
        // It was made on top of what the project does not have.
        this.unnamed.before.dispose();
        this.unnamed = undefined;
      }
      this.catchUp();
    });
  }

  // --- staying in step

  /** Takes the controller's project where the copy differs from it, once no edit is on its way. */
  private catchUp(): void {
    if (this.inStep || this.editsQueued || this.unnamed !== undefined) {
      return;
    }
    this.attempt((document) => {
      if (!uint8ArraysEqual(document.serialize(), this.committed as Uint8Array)) {
        const before = JSON.stringify(this.picture.kept());
        document.dispose();
        this.document = DiagramDocument.open(this.committed as Uint8Array);
        const scene = this.document.scene(this.modelName);
        // A window that was stored, or an equation, changes nothing that is
        // drawn, and a drag under way goes on.
        if (JSON.stringify(scene.elements) !== before) {
          this.drop();
          this.picture.replace(scene);
          if (this.typing !== undefined && this.nameOf(this.typing.uid) === undefined) {
            this.typing = undefined;
          }
          this.changed('replaced');
        }
      }
      this.inStep = true;
    });
  }

  // --- the engine breaking down

  /**
   * Runs an engine call on the copy. An error is an answer: nothing happened. A
   * call that breaks down (a panic, no more memory) leaves the copy unusable.
   * What was drawn stays, and answers to nothing, until the project can be
   * opened again. Edits on their way are the controller's, and land.
   */
  private attempt<T>(call: (document: DiagramDocument) => T): T | undefined {
    if (this.document === undefined || this.disposed) {
      return undefined;
    }
    try {
      return call(this.document);
    } catch (e: unknown) {
      console.error('the diagram engine failed:', e, getPanicMessage() ?? '');
      if (e instanceof SimlinError) {
        return undefined;
      }
    }
    // What the broken copy holds is not given back: releasing it could break
    // down as well.
    this.document = undefined;
    this.drag = undefined;
    this.unnamed = undefined;
    this.typing = undefined;
    this.picture.clear();
    this.host.onError('Something went wrong in the diagram, and your last change may not have been made');
    if (this.editsQueued) {
      this.changed('replaced');
    } else {
      this.reopen();
    }
    return undefined;
  }

  /**
   * Opens the project again after a breakdown, once no edit is on its way. Not
   * being able to open and draw it is the end of it on this thread.
   */
  private reopen(): void {
    if (this.editsQueued || this.disposed) {
      return;
    }
    try {
      this.open();
      this.changed('replaced');
    } catch (e: unknown) {
      console.error('the diagram could not be opened again:', e);
      this.disposed = true;
      this.host.onLost();
    }
  }

  /** Closes the copy. A name being typed is finished first. */
  dispose(): void {
    this.leaveName();
    this.drop();
    this.attempt((document) => {
      this.unnamed?.before.dispose();
      document.dispose();
    });
    this.disposed = true;
  }
}

/** One edit that is two, the second made on the first. */
function followedBy(first: JsonProjectPatch, second: JsonProjectPatch): JsonProjectPatch {
  return { models: [...(first.models ?? []), ...(second.models ?? [])] };
}
