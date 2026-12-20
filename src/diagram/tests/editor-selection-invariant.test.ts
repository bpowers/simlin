// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Issue #529: when the committed selection empties, by whatever way, the details
// panel closes (showDetails -> undefined) and the variable-details tab resets.
// A showDetails left at 'variable' would not be seen at once, since the panel
// also needs a named selected element, but the next *plain single-select* would
// then open the panel, which selection alone never does.
//
// selectionStatePatch is the pure funnel; every selection-assigning setState
// composes it. This test pins both the pure logic and the observable render
// consequence in the real Editor (the diagram and VariableDetails stood in for;
// a real ProjectController whose engine-touching methods are stubbed).

import { describe, it, expect, beforeEach, afterEach, rs } from '@rstest/core';

import * as React from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import * as standIn from './support/stand-in-diagram' with { rstest: 'importActual' };

import { projectFromJson, type JsonProject } from '@simlin/core/datamodel';
import { ProjectController, type ProjectSnapshot } from '../project-controller';

// A project with a single aux 'x' (uid 1) drawn in the main view, so the
// Editor's details flow resolves to a VariableDetails panel when 'x' is
// selected and showDetails is 'variable'.
const projectJson = JSON.stringify({
  name: 'test',
  simSpecs: { startTime: 0, endTime: 10, dt: '1' },
  models: [
    {
      name: 'main',
      stocks: [],
      flows: [],
      auxiliaries: [{ name: 'x', equation: '1' }],
      views: [{ elements: [{ type: 'aux', uid: 1, name: 'x', x: 0, y: 0 }] }],
    },
  ],
});

// Render queryable markers for the two side panels so a test can assert which
// (if either) is showing without depending on their internals. The errors panel
// (ErrorDetails) is model-level and independent of the selection; the variable
// panel (VariableDetails) is selection-tied.
rs.mock('../VariableDetails', () => ({
  __esModule: true,
  VariableDetails: () => React.createElement('div', { 'data-testid': 'var-details' }),
}));
rs.mock('../ErrorDetails', () => ({
  __esModule: true,
  ErrorDetails: () => React.createElement('div', { 'data-testid': 'error-details' }),
}));

// A clickable stand-in for the Status dot so a test can open the errors panel
// (its onClick is the Editor's handleStatusClick, which toggles showDetails to
// 'errors'). The real Status renders an <svg><circle> that is awkward to target.
rs.mock('../Status', () => ({
  __esModule: true,
  Status: ({ onClick }: { onClick: () => void }) =>
    React.createElement('button', { 'data-testid': 'status-toggle', onClick }),
}));

rs.mock('../scene-canvas/open', () => standIn.withoutEngine);

import { Editor, selectionStatePatch, type EditorProps } from '../Editor';

function makeSnapshot(): ProjectSnapshot {
  const project = projectFromJson(JSON.parse(projectJson) as JsonProject);
  return {
    project,
    committed: new Uint8Array(),
    serverVersion: 1,
    status: 'ok',
    cachedErrors: { simError: undefined, modelErrors: [], varErrors: new Map(), unitErrors: new Map() },
    data: new Map(),
    modelName: 'main',
    modelStack: [],
    canUndo: false,
    canRedo: false,
    navResetSeq: 0,
  } as unknown as ProjectSnapshot;
}

function makeProps(): EditorProps {
  return {
    inputFormat: 'json',
    initialProjectJson: projectJson,
    initialProjectVersion: 1,
    name: 'test',
    onSave: async () => 1,
  } as EditorProps;
}

describe('selectionStatePatch (pure funnel)', () => {
  it('closes the variable panel and resets the tab when an empty selection had a variable panel open', () => {
    const patch = selectionStatePatch(new Set<number>(), 'variable');
    expect(patch.selection.size).toBe(0);
    // showDetails is present-and-undefined (spread must overwrite the stale
    // 'variable'), not merely absent.
    expect('showDetails' in patch).toBe(true);
    expect(patch.showDetails).toBeUndefined();
    expect(patch.variableDetailsActiveTab).toBe(0);
  });

  it('leaves an open errors panel alone when the selection empties', () => {
    const patch = selectionStatePatch(new Set<number>(), 'errors');
    expect(patch.selection.size).toBe(0);
    // showDetails is absent -> the merge preserves the current 'errors': the
    // model-level error list must survive deleting a selected variable.
    expect('showDetails' in patch).toBe(false);
    // The tab still resets (harmless prep for the next variable panel).
    expect(patch.variableDetailsActiveTab).toBe(0);
  });

  it('does not reopen a panel when an empty selection had none open', () => {
    const patch = selectionStatePatch(new Set<number>(), undefined);
    expect('showDetails' in patch).toBe(false);
    expect(patch.variableDetailsActiveTab).toBe(0);
  });

  it('leaves showDetails and the tab untouched for a non-empty selection', () => {
    const patch = selectionStatePatch(new Set<number>([1, 2]), 'variable');
    expect([...patch.selection].sort()).toEqual([1, 2]);
    // Absent (not present-undefined): a non-empty select must not disturb an
    // intentionally-open panel or the tab the caller chose.
    expect('showDetails' in patch).toBe(false);
    expect('variableDetailsActiveTab' in patch).toBe(false);
  });
});

describe('Editor empty-selection invariant (issue #529)', () => {
  let snapshot: ProjectSnapshot;

  beforeEach(() => {
    standIn.diagram.props = undefined;
    snapshot = makeSnapshot();
    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockImplementation(() => snapshot);
    // Everything here comes by the diagram's callbacks and the keyboard, so the
    // controller subscription is never fired; return a no-op unsubscribe.
    rs.spyOn(ProjectController.prototype, 'subscribe').mockImplementation(() => () => {});
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'dispose').mockResolvedValue(undefined);
    // The mocked openInitialProject never opens an engine for a delete.
    rs.spyOn(ProjectController.prototype, 'enqueueEnginePatch').mockResolvedValue(true);
  });

  afterEach(() => {
    rs.restoreAllMocks();
  });

  async function renderEditor(): Promise<void> {
    const { container } = render(React.createElement(Editor, makeProps()));
    await standIn.drawn();
    // The keyboard's shortcuts are for the editor that was last pressed.
    fireEvent.pointerDown(container.firstElementChild!);
    fireEvent.pointerUp(container.firstElementChild!);
  }

  function openVariableDetails(): void {
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([1]));
      standIn.diagram.props!.onShowVariableDetails();
    });
  }

  it('deleting the selection closes the panel so a later single-select does not reopen it', async () => {
    await renderEditor();
    openVariableDetails();
    expect(screen.queryByTestId('var-details')).not.toBeNull();

    // Delete the selection: this empties it (and, via selectionStatePatch,
    // resets showDetails). The mocked snapshot is fixed, so 'x' remains
    // selectable afterward -- exactly what makes the stale showDetails
    // observable.
    fireEvent.keyDown(document, { key: 'Delete' });
    // With the selection empty the panel is gone regardless (guarded by the
    // named-selected-element check).
    expect(screen.queryByTestId('var-details')).toBeNull();

    // A plain single-select must NOT reopen the panel: only the show-details
    // affordance does.
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([1]));
    });
    expect(screen.queryByTestId('var-details')).toBeNull();
  });

  it('deleting a variable while the errors panel is open leaves the errors panel open', async () => {
    await renderEditor();

    // Select a variable, then open the model-level errors panel (Status click).
    // The variable panel is NOT shown here (we never invoked show-details), so
    // showDetails is 'errors' with a non-empty selection.
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([1]));
    });
    act(() => {
      fireEvent.click(screen.getByTestId('status-toggle'));
    });
    expect(screen.queryByTestId('error-details')).not.toBeNull();
    expect(screen.queryByTestId('var-details')).toBeNull();

    // Delete the selected variable mid error-triage. The selection empties, but
    // the errors panel is model-level and must STAY open.
    fireEvent.keyDown(document, { key: 'Delete' });
    expect(screen.queryByTestId('error-details')).not.toBeNull();
    expect(screen.queryByTestId('var-details')).toBeNull();
  });

  it('deleting a variable while ITS variable panel is open closes that panel (companion)', async () => {
    await renderEditor();
    openVariableDetails();
    expect(screen.queryByTestId('var-details')).not.toBeNull();

    fireEvent.keyDown(document, { key: 'Delete' });
    // The selection-tied variable panel closes (contrast with the errors panel
    // above, which survives the same gesture).
    expect(screen.queryByTestId('var-details')).toBeNull();
  });

  it('a selection that the diagram empties closes the panel, and a later single-select does not reopen it', async () => {
    await renderEditor();
    openVariableDetails();
    expect(screen.queryByTestId('var-details')).not.toBeNull();

    act(() => standIn.diagram.props!.onSetSelection(new Set()));
    expect(screen.queryByTestId('var-details')).toBeNull();

    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([1]));
    });
    expect(screen.queryByTestId('var-details')).toBeNull();
  });
});
