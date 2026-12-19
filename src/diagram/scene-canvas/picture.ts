// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core

import type { Scene, SceneElement, SceneRect } from '@simlin/engine/scene';

/** What a frame of a drag draws in place of parts of a scene. */
export interface Overlay {
  readonly hidden: readonly number[];
  readonly elements: readonly SceneElement[];
}

const NONE: readonly SceneElement[] = [];

/**
 * A diagram as it is drawn: the scene, and what a drag draws in place of parts
 * of it. Letting go makes the frame that is shown a part of the scene, so an
 * edit costs no new scene.
 */
export class Picture {
  private scene: readonly SceneElement[] = NONE;
  private places: ReadonlyMap<number, number> = new Map();
  /** For an element the drag changes, what is drawn in its place, or undefined for nothing. */
  private instead: ReadonlyMap<number, SceneElement | undefined> = new Map();
  /** What the drag adds, by layer. */
  private added: readonly SceneElement[] = NONE;
  /** The scene's own bounds, which an edit does not move. */
  contentBounds: SceneRect | undefined;

  replace(scene: Scene): void {
    this.contentBounds = scene.contentBounds ?? undefined;
    this.settle(scene.elements);
  }

  /** Shows a frame over the scene, in place of the frame before it. */
  show({ hidden, elements }: Overlay): void {
    const instead = new Map<number, SceneElement | undefined>(hidden.map((uid) => [uid, undefined]));
    const added: SceneElement[] = [];
    for (const element of elements) {
      if (this.places.has(element.uid)) {
        instead.set(element.uid, element);
      } else {
        added.push(element);
      }
    }
    this.instead = instead;
    this.added = added.sort(byLayer);
  }

  /** Shows the scene as it is again. */
  clear(): void {
    this.instead = new Map();
    this.added = NONE;
  }

  /** Makes the frame that is shown the scene. */
  keep(): void {
    if (this.instead.size > 0 || this.added.length > 0) {
      this.settle([...this.elements()].sort(byLayer));
    }
  }

  /** The scene, without the frame that is shown over it. */
  kept(): readonly SceneElement[] {
    return this.scene;
  }

  /** What is drawn, in the order it is drawn. */
  *elements(): Generator<SceneElement> {
    let next = 0;
    for (const element of this.scene) {
      while (next < this.added.length && this.added[next].layer < element.layer) {
        yield this.added[next++];
      }
      const shown = this.instead.has(element.uid) ? this.instead.get(element.uid) : element;
      if (shown !== undefined) {
        yield shown;
      }
    }
    while (next < this.added.length) {
      yield this.added[next++];
    }
  }

  get(uid: number): SceneElement | undefined {
    if (this.instead.has(uid)) {
      return this.instead.get(uid);
    }
    const place = this.places.get(uid);
    return place === undefined ? this.added.find((element) => element.uid === uid) : this.scene[place];
  }

  private settle(elements: readonly SceneElement[]): void {
    this.scene = elements;
    this.places = new Map(elements.map((element, i) => [element.uid, i]));
    this.clear();
  }
}

function byLayer(a: SceneElement, b: SceneElement): number {
  return a.layer - b.layer;
}
