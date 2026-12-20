// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

import * as React from 'react';

import { variableHasError } from '@simlin/core/datamodel';
import type { SceneElement } from '@simlin/engine/scene';

import type { CanvasProps } from '../drawing/Canvas';
import { anyModuleHasModelReference } from '../module-warning';
import { Contents, contentsOf } from './Contents';
import { Hand, type HandProps } from './hand';
import { keepPainted } from './keep-painted';
import { NameEditor } from './NameEditor';
import { fitToScreen, paint, type Marks, type Size, type View } from './paint';
import { drawForPaper } from './paper';
import type { DiagramSession } from './session';
import { themeOf } from './theme';

import styles from './SceneCanvas.module.css';

/** The part of `CanvasProps` that this canvas is told and tells through. */
export type SceneCanvasProps = Pick<
  CanvasProps,
  | 'model'
  | 'view'
  | 'readOnly'
  | 'recenterOffscreenOnMount'
  | 'selectedTool'
  | 'selection'
  | 'pressesDisabled'
  | 'onSetSelection'
  | 'onClearSelectedTool'
  | 'onShowVariableDetails'
  | 'onViewBoxChange'
  | 'onDrillIntoModule'
> & {
  /** What is drawn and edited. Another session is another canvas: give it a key. */
  readonly session: DiagramSession;
};

/**
 * A diagram painted from the engine's scene on one HTML canvas, and edited
 * through the session. React draws what is laid over it; `Hand` does the rest.
 */
export const SceneCanvas = React.memo(function SceneCanvas(props: SceneCanvasProps): React.ReactElement {
  const { session } = props;
  const root = React.useRef<HTMLDivElement>(null);
  const canvas = React.useRef<HTMLCanvasElement>(null);
  const paper = React.useRef<HTMLDivElement>(null);
  const hand = React.useRef<Hand | undefined>(undefined);
  const latest = React.useRef(props);
  latest.current = props;
  const [, redrawName] = React.useReducer((n: number) => n + 1, 0);
  const [contents, setContents] = React.useState('');

  const hasWarning = React.useMemo(() => {
    const { variables } = props.model;
    const modulesWarn = anyModuleHasModelReference(variables);
    return ({ ident, kind }: SceneElement): boolean => {
      const variable = ident === null || kind === 'alias' ? undefined : variables.get(ident);
      return variable !== undefined && (kind !== 'module' || modulesWarn) && variableHasError(variable);
    };
  }, [props.model]);
  const warns = React.useRef(hasWarning);
  warns.current = hasWarning;

  const handProps = (): HandProps => ({
    ...latest.current,
    onOpenModule: (ident) => {
      const variable = latest.current.model.variables.get(ident);
      if (variable?.type === 'module' && variable.modelName) {
        latest.current.onDrillIntoModule(ident, variable.modelName);
      }
    },
  });

  React.useLayoutEffect(() => {
    const [box, surface] = [root.current!, canvas.current!];
    const ctx = surface.getContext('2d')!;
    let told: readonly SceneElement[] | undefined;
    let seen: { readonly view: View; readonly size: Size } | undefined;
    const shown: Pick<Marks, 'series' | 'hasWarning'> = {
      series: (ident) => latest.current.model.variables.get(ident)?.data,
      hasWarning: (element) => warns.current(element),
    };
    const made = new Hand(
      session,
      {
        box: () => surface.getBoundingClientRect(),
        capture: (pointerId) => surface.setPointerCapture(pointerId),
        focus: () => box.focus({ preventScroll: true }),
        focusName: () => box.querySelector('textarea')?.focus({ preventScroll: true }),
        onGrip: (grip) => {
          surface.style.cursor = grip ? 'grab' : '';
        },
        onNaming: redrawName,
        draw: (view, size, marks) => {
          const ratio = fitToScreen(surface, size);
          paint(ctx, session.picture, themeOf(box), view, size, ratio, { ...marks, ...shown });
          seen = { view, size };
          if (session.picture.kept() !== told) {
            told = session.picture.kept();
            React.startTransition(() => setContents(contentsOf(session.picture.kept())));
          }
        },
      },
      handProps(),
    );
    hand.current = made;

    const measure = (): void => made.resize({ width: box.clientWidth, height: box.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    const wheel = (e: WheelEvent): void => {
      // Also where there is no further to zoom, so the page never does instead.
      e.preventDefault();
      made.wheel(e);
    };
    // Safari's own events for a pinch on a trackpad, beside the wheel's.
    const pinch = (e: Event): void => e.preventDefault();
    const pinches = ['gesturestart', 'gesturechange', 'gestureend'];
    const escape = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        made.escape();
      }
    };
    // React listens to these passively, and then they cannot be prevented.
    box.addEventListener('wheel', wheel, { passive: false });
    pinches.forEach((name) => box.addEventListener(name, pinch, { passive: false }));
    window.addEventListener('keydown', escape);
    const leaveIt = keepPainted(box, surface, () => made.invalidate());
    const place = paper.current!;
    const print = (): void => {
      const svg = session.svg();
      if (svg !== undefined && seen !== undefined) {
        drawForPaper(place, svg, session.picture, seen.view, seen.size, shown);
      }
    };
    const printed = (): void => place.replaceChildren();
    window.addEventListener('beforeprint', print);
    window.addEventListener('afterprint', printed);
    return () => {
      made.dispose();
      hand.current = undefined;
      observer.disconnect();
      box.removeEventListener('wheel', wheel);
      pinches.forEach((name) => box.removeEventListener(name, pinch));
      window.removeEventListener('keydown', escape);
      leaveIt();
      window.removeEventListener('beforeprint', print);
      window.removeEventListener('afterprint', printed);
    };
  }, [session]);

  React.useLayoutEffect(() => {
    hand.current?.update(handProps());
  }, [props]);

  const pointer =
    (what: 'pointerDown' | 'pointerMove' | 'pointerUp' | 'pointerCancel') =>
    (e: React.PointerEvent): void => {
      if (what !== 'pointerMove') {
        // Nothing takes the focus or the press from what is being done here.
        e.preventDefault();
        e.stopPropagation();
      }
      hand.current?.[what](e);
    };

  const { naming } = session;
  const label = naming && session.picture.get(naming.uid)?.label;
  const at = label && hand.current?.toCanvas(label.lines[0].x, label.lines[0].y);
  return (
    <div ref={root} className={`${styles.canvas} simlin-canvas`} tabIndex={-1}>
      <div ref={paper} className={styles.paper} aria-hidden />
      <canvas
        ref={canvas}
        aria-hidden
        onPointerDown={pointer('pointerDown')}
        onPointerMove={pointer('pointerMove')}
        onPointerUp={pointer('pointerUp')}
        onPointerCancel={pointer('pointerCancel')}
      />
      <Contents text={contents} />
      {naming && label && at && (
        <div className={styles.overlay}>
          <NameEditor
            key={naming.uid}
            label={label}
            x={at.x}
            y={at.y}
            zoom={hand.current!.zoom}
            text={naming.text}
            error={naming.error}
            onType={(text) => session.typeName(text)}
            onLeave={() => session.finishName()}
            onDone={() => hand.current?.finishName()}
            onCancel={() => hand.current?.cancelName()}
          />
        </div>
      )}
    </div>
  );
});
