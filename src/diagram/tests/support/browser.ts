// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** The parts of a browser that a diagram needs and jsdom lacks: sizes, pointers, a canvas to paint on, and time. */

import { rs } from '@rstest/core';
import { act } from '@testing-library/react';

import { recordedContext, RecordedPath, type RecordedContext } from './recorded-context';

// Built on MouseEvent, whose place and keys jsdom knows.
class PointerEventOnMouse extends MouseEvent {
  readonly pointerId: number;
  readonly pointerType: string;
  readonly isPrimary: boolean;
  constructor(type: string, init: PointerEventInit = {}) {
    super(type, init);
    this.pointerId = init.pointerId ?? 0;
    this.pointerType = init.pointerType ?? 'mouse';
    this.isPrimary = init.isPrimary ?? false;
  }
}

const observers = new Set<ToldResizeObserver>();

/** Tells of a change of size when a test says so (`resizeTo`). */
class ToldResizeObserver {
  readonly targets = new Set<Element>();
  constructor(private readonly callback: ResizeObserverCallback) {}
  observe(target: Element): void {
    this.targets.add(target);
    observers.add(this);
  }
  unobserve(target: Element): void {
    this.targets.delete(target);
  }
  disconnect(): void {
    this.targets.clear();
    observers.delete(this);
  }
  tell(): void {
    this.callback([], this as unknown as ResizeObserver);
  }
}

/** Every element has this size from now on, and those who observe one hear of it. */
export function resizeTo(width: number, height: number): void {
  rs.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(width);
  rs.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(height);
  act(() => observers.forEach((observer) => observer.tell()));
}

/** Makes up what jsdom lacks. Returns what is painted on any canvas; `rs.restoreAllMocks` undoes it. */
export function installBrowser(): RecordedContext {
  const missing: Record<string, unknown> = {
    PointerEvent: PointerEventOnMouse,
    ResizeObserver: ToldResizeObserver,
    Path2D: RecordedPath,
  };
  for (const [name, stand] of Object.entries(missing)) {
    (globalThis as Record<string, unknown>)[name] ??= stand;
  }
  // jsdom's own knows of no pointer but its mouse, and throws for a finger.
  Element.prototype.setPointerCapture = () => {};
  const painted = recordedContext();
  rs.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(painted.ctx as never);
  return painted;
}

/** Time, and the frames of the screen, which pass when a test says so. */
export interface Clock {
  readonly tick: (ms: number) => void;
  readonly frame: (ms?: number) => void;
  /** Lets frames pass until none is asked for. */
  readonly flush: () => void;
}

export function installClock(): Clock {
  let now = 1000;
  let last = 0;
  const pending = new Map<number, FrameRequestCallback>();
  rs.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
    pending.set(++last, callback);
    return last;
  });
  rs.spyOn(window, 'cancelAnimationFrame').mockImplementation((id) => void pending.delete(id));
  rs.spyOn(window.performance, 'now').mockImplementation(() => now);
  const frame = (ms = 16): void => {
    now += ms;
    const due = [...pending.values()];
    pending.clear();
    if (due.length > 0) {
      act(() => due.forEach((callback) => callback(now)));
    }
  };
  const flush = (): void => {
    for (let i = 0; pending.size > 0 && i < 1000; i++) {
      frame();
    }
  };
  return { tick: (ms) => void (now += ms), frame, flush };
}
