// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';
import { act } from '@testing-library/react';

import type { SceneCanvasProps } from '../../scene-canvas/SceneCanvas';
import type { SessionHost } from '../../scene-canvas/session';

/**
 * What stands in for the diagram in a test of the Editor around it, which is
 * told what a person did there by the callbacks it hands the diagram. What a
 * hand on the real one does is in diagram-behaviours.test.tsx.
 *
 *     import * as standIn from './support/stand-in-diagram' with { rstest: 'importActual' };
 *     rs.mock('../scene-canvas/open', () => standIn.withoutEngine);
 *
 * With a real engine, `rs.mock('../scene-canvas/SceneCanvas', () => standIn)`
 * keeps the session that edits, and only leaves out the painting.
 */
export const diagram: {
  /** What the diagram on the page was last given, the last one when there are more. */
  props: SceneCanvasProps | undefined;
} = { props: undefined };

const PROPS = '__props';

export function SceneCanvas(props: SceneCanvasProps): React.ReactElement {
  diagram.props = props;
  return (
    <div
      data-testid="canvas"
      ref={(element) => {
        if (element !== null) {
          Object.assign(element, { [PROPS]: props });
        }
      }}
    />
  );
}

/** What the diagram inside an element was last given. */
export function diagramIn(container: Element): SceneCanvasProps {
  const element = container.querySelector('[data-testid="canvas"]') as unknown as Record<string, SceneCanvasProps>;
  return element[PROPS];
}

/** Says what it would edit, and draws nothing. */
class Session {
  readonly unsent = false;
  readonly naming = undefined;

  constructor(
    private readonly host: SessionHost,
    private modelName: string,
  ) {}

  follow(_committed: unknown, modelName: string): void {
    this.modelName = modelName;
  }

  delete(remove: number[]): void {
    const ops = [{ type: 'editView' as const, payload: { index: 0, upsert: [], remove } }];
    void this.host.submit({
      label: 'delete',
      modelName: this.modelName,
      patch: { models: [{ name: this.modelName, ops }] },
    });
  }

  leaveName(): boolean {
    return false;
  }

  dispose(): void {}
}

export const withoutEngine = {
  loadEngine: async (): Promise<void> => {},
  openDiagram: (host: SessionHost, _committed: unknown, modelName: string) => ({
    session: new Session(host, modelName),
    SceneCanvas,
  }),
};

/** Waits for the diagram, which opens a moment after the project does. */
export async function drawn(is: () => boolean = () => diagram.props !== undefined): Promise<void> {
  for (let i = 0; i < 200 && !is(); i++) {
    await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
  }
  if (!is()) {
    throw new Error('no diagram appeared');
  }
}
