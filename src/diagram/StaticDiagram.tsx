// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';
import clsx from 'clsx';

import './theme.css';

import type { Series } from '@simlin/core/common';
import { groupSeriesByIdent } from '@simlin/core/datamodel';
import { Project } from '@simlin/engine';
import type { Scene, SceneRect } from '@simlin/engine/scene';

import { Contents, contentsOf } from './scene-canvas/Contents';
import { keepPainted } from './scene-canvas/keep-painted';
import { fitToScreen, paint, type Marks } from './scene-canvas/paint';
import { Picture } from './scene-canvas/picture';
import { themeOf } from './scene-canvas/theme';

import styles from './StaticDiagram.module.css';

type Results = ReadonlyMap<string, readonly Series[]>;

/** How many points a picture has for each of the page's when it goes on paper, which is finer than a screen. */
const PRINTED = 3;

/** What a diagram takes up, with some room around it, as in the engine's SVG of it. */
function frameOf({ left, top, right, bottom }: SceneRect): { x: number; y: number; width: number; height: number } {
  const [x, y] = [Math.floor(left) - 10, Math.floor(top) - 10];
  return { x, y, width: Math.ceil(right - x) + 10, height: Math.ceil(bottom - y) + 10 };
}

async function resultsOf(project: Project): Promise<Results> {
  const model = await project.mainModel();
  const run = await model.run();
  const time = run.getSeries('time');
  const series = new Map(run.varNames.map((name) => [name, { name, time, values: run.getSeries(name) }]));
  await run.dispose();
  return groupSeriesByIdent(series);
}

export interface StaticDiagramProps {
  /** The project as it is stored, or as `Project.serializeJson` of the engine writes it. Another one is another picture: give it a key. */
  readonly project: Readonly<Uint8Array> | string;
}

/**
 * The diagram of a project's main model as a still picture, with the results of
 * a run drawn in it when there are any. It answers to nothing.
 */
export function StaticDiagram({ project }: StaticDiagramProps): React.ReactElement | null {
  const [scene, setScene] = React.useState<Scene | 'failed' | undefined>(undefined);
  const [results, setResults] = React.useState<Results | undefined>(undefined);
  const box = React.useRef<HTMLDivElement>(null);
  const canvas = React.useRef<HTMLCanvasElement>(null);

  React.useEffect(() => {
    let gone = false;
    const show = async (): Promise<void> => {
      const opened = await (typeof project === 'string'
        ? Project.openJson(project)
        : Project.openProtobuf(project as Uint8Array));
      try {
        const drawn = await opened.renderScene('main');
        if (gone) {
          return;
        }
        setScene(drawn);
        // A model that cannot run is drawn without results.
        const ran = (await opened.isSimulatable()) ? await resultsOf(opened) : undefined;
        if (!gone) {
          setResults(ran);
        }
      } finally {
        await opened.dispose();
      }
    };
    show().catch((e: unknown) => {
      console.error('a diagram could not be shown:', e);
      if (!gone) {
        setScene((before) => before ?? 'failed');
      }
    });
    return () => {
      gone = true;
    };
  }, [project]);

  const drawn = scene === 'failed' ? undefined : scene;
  const frame = drawn?.contentBounds ? frameOf(drawn.contentBounds) : undefined;
  React.useLayoutEffect(() => {
    if (drawn === undefined || frame === undefined) {
      return;
    }
    const [holder, surface] = [box.current!, canvas.current!];
    const ctx = surface.getContext('2d')!;
    const picture = new Picture();
    picture.replace(drawn);
    const marks: Marks = {
      selection: new Set(),
      target: null,
      box: undefined,
      naming: undefined,
      series: (ident) => results?.get(ident),
      hasWarning: () => false,
    };
    const draw = (fine?: number): void => {
      const size = { width: holder.clientWidth, height: holder.clientHeight };
      const zoom = Math.min(size.width / frame.width, size.height / frame.height);
      if (zoom > 0) {
        const ratio = fitToScreen(surface, size, fine);
        paint(ctx, picture, themeOf(holder), { x: -frame.x, y: -frame.y, zoom }, size, ratio, marks);
      }
    };
    draw();
    const again = (): void => draw();
    const observer = new ResizeObserver(again);
    observer.observe(holder);
    const leaveIt = keepPainted(holder, surface, again);
    const print = (): void => draw(PRINTED);
    window.addEventListener('beforeprint', print);
    window.addEventListener('afterprint', again);
    return () => {
      observer.disconnect();
      leaveIt();
      window.removeEventListener('beforeprint', print);
      window.removeEventListener('afterprint', again);
    };
  }, [drawn, results]);

  if (scene === 'failed') {
    return (
      <p className={styles.failed} role="alert">
        This diagram could not be shown.
      </p>
    );
  }
  if (drawn === undefined) {
    return null;
  }
  return (
    <div
      ref={box}
      className={clsx(styles.still, frame === undefined && styles.empty)}
      style={frame && { aspectRatio: `${frame.width} / ${frame.height}` }}
    >
      <canvas ref={canvas} aria-hidden />
      <Contents text={contentsOf(drawn.elements)} />
    </div>
  );
}
