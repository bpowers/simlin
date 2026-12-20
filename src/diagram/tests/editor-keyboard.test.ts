// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Editor-level keyboard shortcuts beyond undo/redo, and the graceful
// details-panel degradation for a model/view divergence:
//
//  1. Delete/Backspace deletes the current selection -- the ONLY delete
//     affordance for unnamed elements (clouds) and for elements whose details
//     panel cannot open.
//  2. Escape disarms the active creation tool first, then clears selection.
//  3. Keys typed into editable fields never trigger these.
//  4. A selected view element whose variable is MISSING from the model (a
//     corrupted/divergent project) must not crash the editor when the details
//     panel opens; it degrades to no panel so the element can still be
//     selected and keyboard-deleted (the repair path).
//
// What becomes of a delete is in diagram-behaviours.test.tsx.

import { describe, it, expect, beforeEach, afterEach, rs } from '@rstest/core';

import * as React from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

// Mock factories are hoisted above the imports and so cannot close over `React`
// above. This attribute is rstest's synchronous stand-in for jest.requireActual:
// the binding resolves to the real module and is hoisted alongside the factory.
import * as react from 'react' with { rstest: 'importActual' };

import * as standIn from './support/stand-in-diagram' with { rstest: 'importActual' };

import type { StockFlowView, Variable } from '@simlin/core/datamodel';

import { ProjectController, type ProjectSnapshot } from '../project-controller';

// Mock SpeedDial as in editor-tool-deselect.test.ts so tools are queryable.
rs.mock('../components/SpeedDial', () => {
  return {
    __esModule: true,
    default: (p: { children?: React.ReactNode; onClick?: (e: unknown) => void }) =>
      react.createElement(
        'div',
        null,
        react.createElement('button', {
          type: 'button',
          'aria-label': 'dial-fab',
          onClick: (e: unknown) => p.onClick?.(e),
        }),
        p.children,
      ),
    SpeedDialAction: (p: { title: string; selected?: boolean; onClick?: (e: unknown) => void }) =>
      react.createElement('button', {
        type: 'button',
        'aria-label': p.title,
        'data-selected': p.selected ? 'true' : 'false',
        onClick: (e: unknown) => p.onClick?.(e),
      }),
    SpeedDialIcon: () => null,
  };
});

rs.mock('../scene-canvas/open', () => standIn.withoutEngine);

// The details panel itself is not under test; render a marker so tests can
// assert presence/absence without pulling in the full VariableDetails tree.
rs.mock('../VariableDetails', () => ({
  __esModule: true,
  VariableDetails: () => {
    return react.createElement('div', { 'data-testid': 'variable-details' });
  },
}));

import { Editor, type EditorProps } from '../Editor';

function makeView(): StockFlowView {
  return {
    nextUid: 20,
    elements: [
      {
        type: 'aux',
        uid: 9,
        name: 'some var',
        ident: 'some_var',
        var: undefined,
        x: 100,
        y: 100,
        labelSide: 'right',
        isZeroRadius: false,
      },
      // A "ghost": present in the view, but its variable is missing from the
      // model's variables map (the corrupted-project shape).
      {
        type: 'aux',
        uid: 10,
        name: 'ghost',
        ident: 'ghost',
        var: undefined,
        x: 200,
        y: 100,
        labelSide: 'right',
        isZeroRadius: false,
      },
    ],
    viewBox: { x: 0, y: 0, width: 800, height: 600 },
    zoom: 1,
    useLetteredPolarity: false,
  };
}

function makeSnapshot(): ProjectSnapshot {
  const someVar: Variable = {
    type: 'aux',
    ident: 'some_var',
    equation: { type: 'scalar', equation: '1' },
    documentation: '',
    units: '',
    gf: undefined,
    canBeModuleInput: false,
    isPublic: false,
    aiState: undefined,
    data: undefined,
    errors: [],
    unitErrors: [],
    uid: 9,
  } as unknown as Variable;
  return {
    project: {
      name: 'test-project',
      models: new Map([
        [
          'main',
          {
            name: 'main',
            variables: new Map([['some_var', someVar]]),
            views: [makeView()],
            loopMetadata: [],
            groups: [],
          },
        ],
      ]),
      simSpecs: { start: 0, stop: 100, dt: { isReciprocal: false, value: 1 }, timeUnits: 'years' },
    },
    modelName: 'main',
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
    modelStack: [],
    canUndo: false,
    canRedo: false,
    undoRedoQueued: false,
    navResetSeq: 0,
  } as unknown as ProjectSnapshot;
}

function makeProps(overrides: Partial<EditorProps> = {}): EditorProps {
  return {
    inputFormat: 'json',
    initialProjectJson: '{}',
    initialProjectVersion: 1,
    name: 'test-project',
    readOnlyMode: false,
    onSave: async () => 1,
    ...overrides,
  } as EditorProps;
}

// The Editor's document-level shortcut listener only acts for the instance that
// most recently saw pointer/focus activity inside it (editor-key-scope.ts), so a
// test that selects by the diagram's callback presses inside the root once, as
// the click would have.
async function renderEditor(props: EditorProps = makeProps()): Promise<void> {
  const { container } = render(React.createElement(Editor, props));
  await standIn.drawn();
  fireEvent.pointerDown(container.firstElementChild as HTMLElement);
  fireEvent.pointerUp(container.firstElementChild as HTMLElement);
}

const toolSelected = (title: string): boolean => screen.getByLabelText(title).getAttribute('data-selected') === 'true';

describe('Editor keyboard shortcuts', () => {
  let edits: Array<{ label: string; removed: readonly number[] }>;

  beforeEach(() => {
    standIn.diagram.props = undefined;
    edits = [];
    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockReturnValue(makeSnapshot());
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'dispose').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'subscribe').mockReturnValue(() => {});
    rs.spyOn(ProjectController.prototype, 'enqueueEnginePatch').mockImplementation(async ({ label, patch }) => {
      const [op] = patch.models![0].ops;
      edits.push({ label, removed: op.type === 'editView' ? op.payload.remove : [] });
      return true;
    });
  });

  afterEach(() => {
    rs.restoreAllMocks();
  });

  function selectUid(uid: number): void {
    act(() => {
      standIn.diagram.props?.onSetSelection(new Set([uid]));
    });
  }

  it('Delete deletes what is selected, and clears the selection', async () => {
    await renderEditor();
    selectUid(9);

    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });

    expect(edits).toEqual([{ label: 'delete', removed: [9] }]);
    expect(standIn.diagram.props?.selection.size).toBe(0);
  });

  it('Backspace deletes too', async () => {
    await renderEditor();
    selectUid(9);

    await act(async () => {
      fireEvent.keyDown(document, { key: 'Backspace' });
    });

    expect(edits).toHaveLength(1);
  });

  it('Delete with no selection is a no-op', async () => {
    await renderEditor();

    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });

    expect(edits).toHaveLength(0);
  });

  it('Delete in readOnlyMode is a no-op', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    selectUid(9);

    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });

    expect(edits).toHaveLength(0);
  });

  it('Delete typed in an editable field does not delete the selection', async () => {
    await renderEditor();
    selectUid(9);

    const input = document.createElement('input');
    document.body.appendChild(input);
    await act(async () => {
      fireEvent.keyDown(input, { key: 'Delete' });
    });

    expect(edits).toHaveLength(0);
    input.remove();
  });

  it('Escape disarms the active tool before touching the selection', async () => {
    await renderEditor();
    fireEvent.click(screen.getByLabelText('dial-fab'));
    fireEvent.click(screen.getByLabelText('Flow'));
    expect(toolSelected('Flow')).toBe(true);
    selectUid(9);

    act(() => {
      fireEvent.keyDown(document, { key: 'Escape' });
    });
    expect(toolSelected('Flow')).toBe(false);
    // Selection untouched on the first Escape.
    expect(standIn.diagram.props?.selection.has(9)).toBe(true);

    act(() => {
      fireEvent.keyDown(document, { key: 'Escape' });
    });
    expect(standIn.diagram.props?.selection.size).toBe(0);
  });

  it('the ghost element (variable missing from the model) can be selected and keyboard-deleted', async () => {
    // Selecting the ghost with the details panel open must not crash the whole
    // editor in render (getOrThrow on the missing variable), which would ALSO
    // make the element undeletable (the panel is the only other delete
    // affordance).
    await renderEditor();
    selectUid(10);

    // Open the details panel the way a clean click does.
    act(() => {
      standIn.diagram.props?.onShowVariableDetails();
    });

    // No crash: the editor is still rendering (the diagram is alive) and no
    // details panel appears for the ghost.
    expect(standIn.diagram.props).toBeDefined();
    expect(screen.queryByTestId('variable-details')).toBeNull();

    // The repair path: keyboard-delete the ghost.
    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });
    expect(edits).toEqual([{ label: 'delete', removed: [10] }]);
  });

  it('the details panel still renders for a healthy variable', async () => {
    await renderEditor();
    selectUid(9);
    act(() => {
      standIn.diagram.props?.onShowVariableDetails();
    });
    expect(screen.queryByTestId('variable-details')).not.toBeNull();
  });

  it('tells the diagram to ignore presses exactly while an undo or redo is queued', async () => {
    await renderEditor();
    expect(standIn.diagram.props?.pressesDisabled).toBe(false);

    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockReturnValue({
      ...makeSnapshot(),
      undoRedoQueued: true,
    } as ProjectSnapshot);
    standIn.diagram.props = undefined;
    await renderEditor();
    expect(standIn.diagram.props!.pressesDisabled).toBe(true);
  });
});
