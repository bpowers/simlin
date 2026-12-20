// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The onSelectionChanged prop fires after each *committed* selection change with
// the canonical idents, and NOT on the first mount: from an effect keyed on the
// committed selection, so also for a selection that no click changed (a deletion,
// module drill-in/back, an undo's reset), and not for a Set with the same
// contents (undo/navigate-back).

import { describe, it, expect, beforeEach, afterEach, rs } from '@rstest/core';

import * as React from 'react';
import { act, render } from '@testing-library/react';

import * as standIn from './support/stand-in-diagram' with { rstest: 'importActual' };

import { projectFromJson, type JsonProject } from '@simlin/core/datamodel';
import { ProjectController, type ProjectSnapshot } from '../project-controller';

// A project with two auxes ('a' uid 1, 'b' uid 2) so getSelectionIdents maps
// the selected uids back to canonical idents.
const projectJson = JSON.stringify({
  name: 'test',
  simSpecs: { startTime: 0, endTime: 10, dt: '1' },
  models: [
    {
      name: 'main',
      stocks: [],
      flows: [],
      auxiliaries: [
        { name: 'a', equation: '1' },
        { name: 'b', equation: '1' },
      ],
      views: [
        {
          elements: [
            { type: 'aux', uid: 1, name: 'a', x: 0, y: 0 },
            { type: 'aux', uid: 2, name: 'b', x: 0, y: 0 },
          ],
        },
      ],
    },
  ],
});

rs.mock('../scene-canvas/open', () => standIn.withoutEngine);

import { Editor, type EditorProps } from '../Editor';

function makeSnapshot(navResetSeq = 0): ProjectSnapshot {
  const project = projectFromJson(JSON.parse(projectJson) as JsonProject);
  return {
    project,
    committed: new Uint8Array(),
    serverVersion: 1,
    status: 'ok',
    cachedErrors: {
      simError: undefined,
      modelErrors: [],
      varErrors: new Map(),
      unitErrors: new Map(),
      varWarnings: new Map(),
    },
    data: new Map(),
    modelName: 'main',
    modelStack: [],
    canUndo: false,
    canRedo: false,
    navResetSeq,
  } as unknown as ProjectSnapshot;
}

function makeProps(onSelectionChanged?: (idents: string[]) => void): EditorProps {
  return {
    inputFormat: 'json',
    initialProjectJson: projectJson,
    initialProjectVersion: 1,
    name: 'test',
    onSave: async () => 1,
    onSelectionChanged,
  } as EditorProps;
}

describe('Editor onSelectionChanged (post-commit effect)', () => {
  let snapshot: ProjectSnapshot;
  let listener: (() => void) | undefined;

  beforeEach(() => {
    standIn.diagram.props = undefined;
    listener = undefined;
    snapshot = makeSnapshot();
    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockImplementation(() => snapshot);
    rs.spyOn(ProjectController.prototype, 'subscribe').mockImplementation((l: () => void) => {
      listener = l;
      return () => {
        listener = undefined;
      };
    });
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'dispose').mockResolvedValue(undefined);
  });

  afterEach(() => {
    rs.restoreAllMocks();
  });

  async function renderEditor(cb?: (idents: string[]) => void): Promise<void> {
    render(React.createElement(Editor, makeProps(cb)));
    await standIn.drawn();
  }

  function setSelection(sel: ReadonlySet<number>): void {
    act(() => {
      standIn.diagram.props!.onSetSelection(sel);
    });
  }

  // Publish a new snapshot through the controller subscription, as the real
  // controller does after an edit/undo. A bumped navResetSeq is the undo-driven
  // navigation reset.
  function publish(next: ProjectSnapshot): void {
    snapshot = next;
    act(() => {
      listener?.();
    });
  }

  it('does not fire on initial mount', async () => {
    const callback = rs.fn();
    await renderEditor(callback);
    expect(callback).not.toHaveBeenCalled();
  });

  it('invokes onSelectionChanged with the canonical idents after the selection commits', async () => {
    const callback = rs.fn();
    await renderEditor(callback);

    setSelection(new Set([1, 2]));

    expect(callback).toHaveBeenCalledTimes(1);
    expect(callback).toHaveBeenCalledWith(['a', 'b']);
  });

  it('passes an empty array when the selection becomes empty', async () => {
    const callback = rs.fn();
    await renderEditor(callback);

    setSelection(new Set([1]));
    callback.mockClear();

    setSelection(new Set());

    expect(callback).toHaveBeenCalledTimes(1);
    expect(callback).toHaveBeenCalledWith([]);
  });

  it('does not fire when the committed selection is unchanged (content-equal Set)', async () => {
    // A re-render that commits a content-identical but distinct Set (the
    // undo/navigate-back restoredSelection scenario) must NOT re-notify the
    // host: the guard uses setsEqual, not reference equality.
    const callback = rs.fn();
    await renderEditor(callback);

    setSelection(new Set([1]));
    callback.mockClear();

    // A fresh Set with identical contents.
    setSelection(new Set([1]));

    expect(callback).not.toHaveBeenCalled();
  });

  it('does not throw when onSelectionChanged is omitted', async () => {
    await renderEditor(undefined);
    expect(() => setSelection(new Set([1]))).not.toThrow();
  });

  it('fires (with []) when a navResetSeq bump clears the selection (undo-driven reset)', async () => {
    // The undo-driven navigation reset clears selection/details/tool via the
    // navReset effect, never routing through handleSelection. The post-commit
    // selection effect still observes the committed clear and notifies the host.
    const callback = rs.fn();
    await renderEditor(callback);

    setSelection(new Set([1]));
    callback.mockClear();

    // Restoring a project that no longer contains the viewed model bumps
    // navResetSeq; the Editor's navReset effect clears the selection.
    publish(makeSnapshot(1));

    expect(callback).toHaveBeenCalledTimes(1);
    expect(callback).toHaveBeenCalledWith([]);
  });
});
