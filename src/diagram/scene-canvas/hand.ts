// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

import type { Rect as ViewRect, UID } from '@simlin/core/datamodel';
import { setsEqual } from '@simlin/core/common';
import type { Hit, Outcome, PointerKind, Press, Tool } from '@simlin/engine/diagram-document';

import type { Marks, Size, View } from './paint';
import type { DiagramSession } from './session';
import {
  calculateVelocity,
  centerOffsetForBounds,
  fittedOffset,
  isDiagramOffscreen,
  isMomentumDone,
  isRenderableZoom,
  momentumOffsetAt,
  pinchOffset,
  pinchZoom,
  resizeViewBox,
  VELOCITY_THRESHOLD,
  wheelPanOffset,
  wheelZoom,
  zoomAroundPoint,
  type Point,
  type VelocitySample,
} from './viewport';

/** What the hand is told by the host, each time it changes. */
export interface HandProps {
  readonly view: { readonly viewBox: ViewRect; readonly zoom: number };
  readonly selection: ReadonlySet<UID>;
  readonly selectedTool: Tool | undefined;
  /** Nothing can be edited: only selected, looked around in, and opened. */
  readonly readOnly: boolean;
  /** An undo is on its way, and an edit made now would be made on what it takes away. */
  readonly pressesDisabled: boolean;
  /** Whether a diagram that is out of sight when it opens is brought back: not when the host carried the window over from where a person had it. */
  readonly recenterOffscreenOnMount: boolean;
  readonly onSetSelection: (selection: ReadonlySet<UID>) => void;
  readonly onClearSelectedTool: () => void;
  readonly onShowVariableDetails: () => void;
  readonly onViewBoxChange: (viewBox: ViewRect, zoom: number) => void;
  /** A module was opened by a double click. */
  readonly onOpenModule: (ident: string) => void;
}

/** The part of the page the hand works on. */
export interface Surface {
  /** Where the canvas is on the page. */
  readonly box: () => { readonly left: number; readonly top: number };
  readonly capture: (pointerId: number) => void;
  readonly focus: () => void;
  /** Gives the keyboard back to the open name editor. */
  readonly focusName: () => void;
  /** Whether the pointer is on an end that can be taken hold of. */
  readonly onGrip: (grip: boolean) => void;
  readonly draw: (view: View, size: Size, marks: Pick<Marks, 'selection' | 'target' | 'box' | 'naming'>) => void;
  /** The name editor opened, closed, moved, or has something to say. */
  readonly onNaming: () => void;
}

export interface PointerInput {
  readonly pointerId: number;
  readonly pointerType: string;
  readonly button: number;
  readonly buttons: number;
  readonly clientX: number;
  readonly clientY: number;
  readonly shiftKey: boolean;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
}

export interface WheelInput {
  readonly deltaX: number;
  readonly deltaY: number;
  readonly deltaMode: number;
  readonly clientX: number;
  readonly clientY: number;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
}

/** What the pointers that are down are doing. */
type Act =
  | {
      readonly kind: 'press';
      readonly pointerId: number;
      readonly press: Press;
      readonly from: Point;
      /** Whether the engine takes it further than a tap, as it does not for a viewer. */
      readonly drags: boolean;
      /** Whether it pans when it goes further, as a finger's on nothing does. */
      readonly pans: boolean;
      /** What is drawn as selected while it is held. */
      selection: ReadonlySet<UID>;
      /** Where the pointer is on the page, once it has gone further than a click does. */
      to: Point | undefined;
      /** What the drag's last frame says beside what it draws. */
      target: Marks['target'];
      band: boolean;
    }
  | {
      readonly kind: 'pan';
      readonly pointerId: number;
      readonly held: Point;
      samples: VelocitySample[];
      moved: boolean;
    }
  | { readonly kind: 'pinch'; readonly apart: number; readonly zoom: number; readonly held: Point };

/**
 * How near a pointer is on something, in pixels. Unverified against people's
 * hands beyond this team's: a fingertip covers about 45 pixels, a pen's tip is
 * hidden by itself, a mouse's is a point.
 */
const REACH: Readonly<Record<PointerKind, number>> = { mouse: 4, pencil: 8, touch: 22 };
/** A press that wanders no further than this many pixels is a click: hands are not still, on a trackpad or a screen least of all. */
const CLICK_WANDER = 5;
/** Two taps in the same place within this long are a double click. */
const DOUBLE_CLICK_MS = 500;
/** How long after the last wheel event the window has settled. */
const SETTLE_MS = 200;

const EMPTY: ReadonlySet<UID> = new Set();

/**
 * Turns what a person's hand does on a diagram into calls of its session, and
 * what the session answers into what is drawn and what the host is told. Where
 * the window looks is the hand's while it moves, and the host's once it rests.
 */
export class Hand {
  private readonly session: DiagramSession;
  private readonly surface: Surface;
  private props: HandProps;

  private view: View;
  private size: Size = { width: 0, height: 0 };
  /** The window as the host last had it. */
  private given: View;
  /** Whether the window has moved since the host was told. */
  private unsettled = false;
  private opened = false;
  private settling: ReturnType<typeof setTimeout> | undefined;
  private coast: number | undefined;

  private readonly down = new Map<number, Point>();
  private act: Act | undefined;
  private tapped: { readonly hit: Hit; readonly at: number } | undefined;
  private drawing: number | undefined;

  constructor(session: DiagramSession, surface: Surface, props: HandProps) {
    this.session = session;
    this.surface = surface;
    this.props = props;
    this.given = this.view = windowOf(props);
    session.onChange = (change) => {
      if (change === 'replaced' && this.act?.kind === 'press') {
        // What was being done was planned on a diagram that is gone.
        this.act = undefined;
      }
      this.surface.onNaming();
      this.invalidate();
    };
  }

  dispose(): void {
    this.session.onChange = () => {};
    this.session.drop();
    clearTimeout(this.settling);
    this.stopCoast();
    if (this.drawing !== undefined) {
      window.cancelAnimationFrame(this.drawing);
    }
  }

  // --- what the host says

  update(props: HandProps): void {
    const before = this.props;
    this.props = props;
    const given = windowOf(props);
    const moved = !sameWindow(given, this.given);
    this.given = given;
    // At rest, what is shown is the window the host has. While it is being moved
    // here the host has the one from before, and if that changes the host moved
    // it, which ends a pan, a pinch or a coast.
    if (!sameWindow(given, this.view) && (moved || !this.unsettled)) {
      this.stopCoast();
      clearTimeout(this.settling);
      this.unsettled = false;
      this.view = given;
      if (this.act?.kind === 'pan' || this.act?.kind === 'pinch') {
        this.act = undefined;
        this.down.clear();
      }
    }
    if (props.readOnly && !before.readOnly) {
      this.cancelName();
      this.giveUp();
    }
    this.invalidate();
  }

  /** Takes the canvas's size. A hidden canvas has none, and the last one stands. */
  resize(size: Size): void {
    if (size.width === 0 || size.height === 0) {
      return;
    }
    const before = this.size;
    this.size = size;
    if (!this.opened) {
      this.opened = true;
      this.open();
    } else if (!this.unsettled && (size.width !== before.width || size.height !== before.height)) {
      const [dx, dy] = [size.width - before.width, size.height - before.height];
      const { x, y } = resizeViewBox(this.view, dx, dy, size.width, size.height);
      this.look({ ...this.view, x, y });
      this.settle();
    }
    // At once: a canvas that changed size is blank until it is painted.
    this.paint();
  }

  /** Puts the diagram where it was in the window it was stored with, or in the middle when that is out of sight. */
  private open(): void {
    const { size } = this;
    const { viewBox, zoom: stored } = this.props.view;
    const { zoom } = this.view;
    const bounds = this.session.picture.contentBounds;
    let { x, y } = viewBox;
    const asStored =
      viewBox.width === size.width && viewBox.height === size.height && isFinite(x) && isFinite(y) && stored === zoom;
    if (!asStored) {
      ({ x, y } = fittedOffset(bounds, viewBox, zoom, size));
    }
    const offscreen = bounds !== undefined && isDiagramOffscreen(bounds, { x, y }, zoom, size);
    if (offscreen && this.props.recenterOffscreenOnMount) {
      ({ x, y } = centerOffsetForBounds(bounds, zoom, size));
    }
    this.view = { x, y, zoom };
    if (!asStored || !sameWindow(this.view, this.given)) {
      this.unsettled = true;
      this.settle();
    }
  }

  // --- where the window looks

  /** Where the canvas shows a point of the diagram. */
  toCanvas(x: number, y: number): Point {
    const { view } = this;
    return { x: (x + view.x) * view.zoom, y: (y + view.y) * view.zoom };
  }

  get zoom(): number {
    return this.view.zoom;
  }

  /** A point of the page in the diagram's units, from the canvas's corner. */
  private onCanvas(p: Point, zoom = this.view.zoom): Point {
    const { left, top } = this.surface.box();
    return { x: (p.x - left) / zoom, y: (p.y - top) / zoom };
  }

  private toModel(p: Point): Point {
    const { x, y } = this.onCanvas(p);
    return { x: x - this.view.x, y: y - this.view.y };
  }

  private look(view: View): void {
    this.view = view;
    this.unsettled = true;
    this.invalidate();
  }

  /** Tells the host where the window has come to rest. */
  private settle(): void {
    clearTimeout(this.settling);
    if (!this.unsettled) {
      return;
    }
    this.unsettled = false;
    const { x, y, zoom } = this.view;
    this.props.onViewBoxChange({ x, y, width: this.size.width, height: this.size.height }, zoom);
  }

  private settleSoon(): void {
    clearTimeout(this.settling);
    this.settling = setTimeout(() => {
      // A pan, a pinch or a coast that took over tells the host itself.
      if (this.coast === undefined && this.act?.kind !== 'pan' && this.act?.kind !== 'pinch') {
        this.settle();
      }
    }, SETTLE_MS);
  }

  wheel(e: WheelInput): void {
    this.interruptCoast();
    const { zoom } = this.view;
    if (e.ctrlKey || e.metaKey) {
      const to = wheelZoom(zoom, e.deltaY);
      if (!to.changed) {
        return;
      }
      const at = { x: e.clientX, y: e.clientY };
      this.look({ ...zoomAroundPoint(this.view, this.onCanvas(at), this.onCanvas(at, to.zoom)), zoom: to.zoom });
    } else {
      const by = { x: e.deltaX, y: e.deltaY, mode: e.deltaMode };
      this.look({ ...wheelPanOffset(this.view, by, zoom, this.size), zoom });
    }
    this.settleSoon();
  }

  private stopCoast(): void {
    if (this.coast !== undefined) {
      window.cancelAnimationFrame(this.coast);
      this.coast = undefined;
    }
  }

  private interruptCoast(): void {
    if (this.coast !== undefined) {
      this.stopCoast();
      this.settleSoon();
    }
  }

  /** Lets a pan run on at the speed it was let go with. */
  private letGo(samples: readonly VelocitySample[]): void {
    const started = window.performance.now();
    const speed = calculateVelocity(samples, started);
    if (Math.hypot(speed.x, speed.y) <= VELOCITY_THRESHOLD) {
      this.settle();
      return;
    }
    const from = this.view;
    const run = (now: number): void => {
      const seconds = Math.max(0, now - started) / 1000;
      if (isMomentumDone(speed, seconds)) {
        this.coast = undefined;
        this.settle();
        return;
      }
      this.look({ ...momentumOffsetAt(from, speed, seconds), zoom: from.zoom });
      this.coast = window.requestAnimationFrame(run);
    };
    this.coast = window.requestAnimationFrame(run);
  }

  // --- pointers

  pointerDown(e: PointerInput): void {
    const at = { x: e.clientX, y: e.clientY };
    if (this.session.naming !== undefined) {
      this.finishName();
      return;
    }
    // A third finger is nothing, and so is a button past the right one.
    if (this.down.size >= 2 || e.button > 2) {
      return;
    }
    this.down.set(e.pointerId, at);
    this.surface.capture(e.pointerId);
    this.interruptCoast();
    if (this.down.size === 2) {
      this.giveUp();
      if (e.pointerType === 'touch') {
        const { apart, middle } = this.fingers();
        const under = this.toModel(middle);
        this.act = { kind: 'pinch', apart, zoom: this.view.zoom, held: under };
      }
      return;
    }
    const point = this.toModel(at);
    const pointer = kindOf(e.pointerType);
    const reach = REACH[pointer] / this.view.zoom;
    const hit = this.session.hitTest(point.x, point.y, reach);
    const { selection, selectedTool, readOnly, pressesDisabled } = this.props;
    // The Link tool starts nothing from nothing, and stays in hand: such a press
    // is as one with no tool, by which a mouse draws a selection box and a finger
    // pans. A right click only selects.
    const idle = (selectedTool === 'link' && hit === undefined) || e.button === 2;
    const press: Press = {
      ...point,
      hit,
      tool: idle ? undefined : selectedTool,
      selection: [...selection],
      toggle: e.shiftKey || e.ctrlKey || e.metaKey,
      pointer,
      targetSlop: reach,
    };
    const pan = (): void => {
      this.act = { kind: 'pan', pointerId: e.pointerId, held: point, samples: [], moved: false };
    };
    if (e.button === 2) {
      // Done where it is pressed: the browser's menu takes the release.
      this.down.delete(e.pointerId);
      if (!pressesDisabled) {
        this.apply(this.session.tap(press));
      }
      return;
    }
    if (e.button === 1 || (hit === undefined && e.shiftKey && selectedTool === undefined)) {
      pan();
      return;
    }
    const drags = !pressesDisabled && (!readOnly || hit === undefined);
    if (drags && !this.session.begin(press)) {
      // A finger on nothing pans, and is a tap if it does not move.
      this.act = this.pressAct(e.pointerId, press, at, false);
      return;
    }
    const act = this.pressAct(e.pointerId, press, at, drags);
    if (drags) {
      const { kind, selection: held } = this.session.peek(point.x, point.y) ?? { kind: null, selection: [] };
      act.selection = new Set(held);
      if (press.tool !== undefined && !kind?.startsWith('create')) {
        // A tool that means nothing here is put down.
        this.props.onClearSelectedTool();
      }
    }
    this.act = act;
    this.invalidate();
  }

  private pressAct(pointerId: number, press: Press, from: Point, drags: boolean): Extract<Act, { kind: 'press' }> {
    const { selection } = this.props;
    // Not when nothing is known of what it is on.
    const pans = press.hit === undefined && !this.session.waits;
    return { kind: 'press', pointerId, press, from, drags, pans, selection, to: undefined, target: null, band: false };
  }

  pointerMove(e: PointerInput): void {
    const { act } = this;
    const at = { x: e.clientX, y: e.clientY };
    if (this.down.size === 0 && e.pointerType === 'mouse') {
      const { x, y } = this.toModel(at);
      const part = this.props.readOnly ? undefined : this.session.hitTest(x, y, REACH.mouse / this.view.zoom)?.part;
      this.surface.onGrip(part === 'source' || part === 'arrowhead');
    }
    if (!this.down.has(e.pointerId) || act === undefined) {
      return;
    }
    if (e.pointerType === 'mouse' && e.buttons === 0) {
      // It was let go where the page did not see it.
      this.pointerCancel(e);
      return;
    }
    this.down.set(e.pointerId, at);
    switch (act.kind) {
      case 'pinch': {
        const { apart, middle } = this.fingers();
        if (this.down.size === 2 && apart > 0 && act.apart > 0) {
          const zoom = pinchZoom(act.zoom, apart / act.apart);
          this.look({ ...pinchOffset(this.onCanvas(middle, zoom), act.held), zoom });
        }
        break;
      }
      case 'pan':
        this.pan(act, at);
        break;
      case 'press': {
        const far = Math.hypot(at.x - act.from.x, at.y - act.from.y) > CLICK_WANDER;
        if (act.to === undefined && !far) {
          break;
        }
        if (act.drags) {
          act.to = at;
          this.invalidate();
        } else if (act.pans && !this.props.pressesDisabled) {
          const pan: Act = { kind: 'pan', pointerId: e.pointerId, held: act.press, samples: [], moved: false };
          this.act = pan;
          this.pan(pan, at);
        } else {
          // Nothing to drag, and no longer a tap.
          act.to = at;
        }
      }
    }
  }

  private pan(act: Extract<Act, { kind: 'pan' }>, at: Point): void {
    const { x, y } = this.onCanvas(at);
    const now = window.performance.now();
    const offset = { x: x - act.held.x, y: y - act.held.y };
    act.moved = true;
    act.samples = [...act.samples.filter((s) => now - s.timestamp < SETTLE_MS), { ...offset, timestamp: now }];
    this.look({ ...offset, zoom: this.view.zoom });
  }

  private fingers(): { apart: number; middle: Point } {
    const [a, b] = [...this.down.values()];
    return { apart: Math.hypot(a.x - b.x, a.y - b.y), middle: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 } };
  }

  pointerUp(e: PointerInput): void {
    const { act } = this;
    if (!this.down.delete(e.pointerId) || act === undefined) {
      return;
    }
    this.act = undefined;
    switch (act.kind) {
      case 'pinch':
        // The finger that is left starts nothing new.
        this.down.clear();
        this.settle();
        break;
      case 'pan':
        this.letGo(act.samples);
        break;
      case 'press':
        if (act.to === undefined) {
          this.tap(act);
        } else if (act.drags) {
          const { x, y } = this.toModel({ x: e.clientX, y: e.clientY });
          const outcome = this.session.release(x, y);
          if (outcome?.commit !== 'none') {
            this.apply(outcome);
          }
        }
    }
    if (this.session.naming === undefined) {
      this.surface.focus();
    }
    this.invalidate();
  }

  pointerCancel(e: { readonly pointerId: number }): void {
    if (this.down.delete(e.pointerId)) {
      this.giveUp();
    }
  }

  /** Gives up what the pointers are doing, and changes nothing. A window that moved stays where it is. */
  giveUp(): void {
    const { act } = this;
    this.act = undefined;
    if (act?.kind === 'press') {
      this.session.drop();
    } else if (act !== undefined) {
      this.settle();
    }
    this.invalidate();
  }

  /** Escape, while something is held. */
  escape(): void {
    if (this.act?.kind === 'press') {
      this.giveUp();
    }
  }

  private tap({ press, drags }: Extract<Act, { kind: 'press' }>): void {
    const at = window.performance.now();
    const { hit } = press;
    this.session.drop();
    const { tapped } = this;
    const twice =
      hit !== undefined &&
      tapped !== undefined &&
      tapped.hit.uid === hit.uid &&
      tapped.hit.part === hit.part &&
      at - tapped.at < DOUBLE_CLICK_MS;
    this.tapped = hit === undefined || twice ? undefined : { hit, at };
    if (twice) {
      const element = this.session.picture.get(hit.uid);
      if (hit.part === 'label' && drags && press.tool === undefined) {
        this.props.onSetSelection(new Set([hit.uid]));
        this.session.openName(hit.uid);
        return;
      }
      if (hit.part === 'body' && element?.kind === 'module' && element.ident !== null) {
        this.props.onOpenModule(element.ident);
        return;
      }
    }
    if (!this.props.pressesDisabled) {
      this.apply(this.session.tap(press));
    }
  }

  /**
   * Passes on what a tap or a drag came to. A tap that changes nothing of the
   * selection still means something: it opens the details of what is selected
   * already, and one on nothing closes what is open.
   */
  private apply(outcome: Outcome | undefined): void {
    if (outcome === undefined) {
      return;
    }
    if (outcome.handoff !== null) {
      this.select(EMPTY);
      return;
    }
    this.select(new Set(outcome.selection));
    if (outcome.details) {
      this.props.onShowVariableDetails();
    }
  }

  private select(selection: ReadonlySet<UID>): void {
    // An empty selection is told each time: a click on nothing also closes
    // what is open without one.
    if (selection.size === 0 || !setsEqual(selection, this.props.selection)) {
      this.props.onSetSelection(selection);
    }
  }

  // --- names

  /**
   * Finishes the name by the canvas's own means: Enter, or a press on it. One
   * that is refused gets the keyboard back, to be put right or given up: until
   * then the canvas does nothing else.
   */
  finishName(): void {
    if (this.session.finishName()) {
      this.nameClosed();
    } else {
      this.surface.focusName();
    }
  }

  cancelName(): void {
    if (this.session.naming !== undefined) {
      this.session.cancelName();
      this.nameClosed();
    }
  }

  private nameClosed(): void {
    this.props.onSetSelection(EMPTY);
    this.surface.focus();
    this.invalidate();
  }

  // --- drawing

  invalidate(): void {
    this.drawing ??= window.requestAnimationFrame(() => {
      this.drawing = undefined;
      this.paint();
    });
  }

  /** Plans the drag with the pointer at a point of the page. */
  private follow(act: Extract<Act, { kind: 'press' }>, to: Point): void {
    if (!act.drags) {
      return;
    }
    const { x, y } = this.toModel(to);
    const frame = this.session.move(x, y);
    if (frame !== undefined) {
      act.selection = new Set(frame.selection);
      act.target = frame.target;
      act.band = frame.kind === 'rubberBand';
    }
  }

  private paint(): void {
    if (this.size.width === 0 || this.size.height === 0) {
      return;
    }
    const press = this.act?.kind === 'press' ? this.act : undefined;
    if (press?.to !== undefined) {
      this.follow(press, press.to);
    }
    const naming = this.session.naming?.uid;
    const to = press?.band && press.to ? this.toModel(press.to) : undefined;
    this.surface.draw(this.view, this.size, {
      selection: press?.selection ?? (naming === undefined ? this.props.selection : new Set([naming])),
      target: press?.target ?? null,
      box: press && to && boxBetween(press.press, to),
      naming,
    });
    if (naming !== undefined) {
      this.surface.onNaming();
    }
  }
}

function windowOf({ view }: HandProps): View {
  return { x: view.viewBox.x, y: view.viewBox.y, zoom: isRenderableZoom(view.zoom) ? view.zoom : 1 };
}

function sameWindow(a: View, b: View): boolean {
  return a.x === b.x && a.y === b.y && a.zoom === b.zoom;
}

function boxBetween(a: Point, b: Point): { x: number; y: number; width: number; height: number } {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), width: Math.abs(a.x - b.x), height: Math.abs(a.y - b.y) };
}

function kindOf(pointerType: string): PointerKind {
  return pointerType === 'touch' ? 'touch' : pointerType === 'pen' ? 'pencil' : 'mouse';
}
