// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// readOnlyMode is the app's "viewing someone else's public project" state
// (issue #935). Persistence is already a host-side no-op there, so every LOCAL
// mutation affordance must be inert too -- otherwise the editor is "editable
// but unsavable" and edits silently evaporate. These tests pin the Editor-level
// capability gate:
//
//  - nothing that was asked for changes the project (no controller mutation
//    calls), and the diagram is told it is read-only: what a hand on it can do
//    then is in diagram-behaviours.test.tsx;
//  - the creation toolbar (SpeedDial) and UndoRedoBar are hidden, and keyboard
//    undo/redo is inert even when history exists;
//  - what stays ALIVE: selection, pan/zoom (viewbox updates), and opening the
//    details panel for inspection (rendered read-only);
//  - the persistent "View only" pill reflects the CURRENT readOnlyMode: it
//    appears/disappears as the prop flips (replacing the once-latched mount
//    toast, which could go stale for an owner whose identity resolved late);
//  - flips in BOTH directions are deterministic: editable -> read-only disarms
//    the creation tool and remounts an open details panel as read-only
//    (discarding in-flight panel edits); read-only -> editable restores the
//    affordances without resurrecting a previously-armed tool.

import { describe, it, expect, beforeEach, afterEach, rs } from '@rstest/core';

import * as React from 'react';
import { act, fireEvent, render, screen, type RenderResult } from '@testing-library/react';

// Mock factories are hoisted above the imports and so cannot close over `React`
// above. This attribute is rstest's synchronous stand-in for jest.requireActual:
// the binding resolves to the real module and is hoisted alongside the factory.
import * as react from 'react' with { rstest: 'importActual' };

import * as standIn from './support/stand-in-diagram' with { rstest: 'importActual' };

import type { GraphicalFunction, StockFlowView, Variable } from '@simlin/core/datamodel';

import { ProjectController, type ProjectSnapshot } from '../project-controller';
import type { VariableDetails as VariableDetailsType } from '../VariableDetails';
import type { ModuleDetails as ModuleDetailsType } from '../ModuleDetails';

// Mock SpeedDial as in editor-keyboard.test.ts so tools are queryable.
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

// Record the props the Editor hands VariableDetails plus a mount counter: a
// readOnly flip must REMOUNT the panel (key change) so its Slate editors
// re-seed from the committed model, discarding in-flight text.
type VariableDetailsProps = React.ComponentProps<typeof VariableDetailsType>;
let variableDetailsProps: VariableDetailsProps | undefined;
let variableDetailsMounts = 0;
rs.mock('../VariableDetails', () => ({
  __esModule: true,
  VariableDetails: (p: VariableDetailsProps) => {
    variableDetailsProps = p;
    react.useEffect(() => {
      variableDetailsMounts += 1;
    }, []);
    return react.createElement('div', { 'data-testid': 'variable-details' });
  },
}));

// Same for ModuleDetails, so the module-side handler guards are exercisable:
// the Editor passes its REAL handlers to the panel even in read-only mode (the
// panel renders them inert), so invoking these props directly probes the
// Editor-internal isReadOnly() guards.
type ModuleDetailsProps = React.ComponentProps<typeof ModuleDetailsType>;
let moduleDetailsProps: ModuleDetailsProps | undefined;
rs.mock('../ModuleDetails', () => ({
  __esModule: true,
  ModuleDetails: (p: ModuleDetailsProps) => {
    moduleDetailsProps = p;
    return react.createElement('div', { 'data-testid': 'module-details' });
  },
}));

// Capture the drawer props so the sim-specs read-only wiring is observable.
interface DrawerPropsLike {
  readOnly?: boolean;
  onDelete?: () => Promise<void>;
  onDownloadXmile: () => void;
  onSimSpecCommit: (field: 'startTime' | 'stopTime' | 'dt' | 'timeUnits', value: number | string) => void;
}
let drawerProps: DrawerPropsLike | undefined;
rs.mock('../ModelPropertiesDrawer', () => ({
  __esModule: true,
  ModelPropertiesDrawer: (p: DrawerPropsLike) => {
    drawerProps = p;
    return null;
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
      {
        type: 'module',
        uid: 11,
        name: 'mod',
        ident: 'mod',
        var: undefined,
        x: 300,
        y: 100,
        labelSide: 'bottom',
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
  const modVar: Variable = {
    type: 'module',
    ident: 'mod',
    modelName: 'sub',
    references: [],
    documentation: '',
    units: '',
    canBeModuleInput: false,
    isPublic: false,
    dataSource: undefined,
    data: undefined,
    errors: [],
    unitErrors: [],
    uid: 11,
  } as unknown as Variable;
  return {
    project: {
      name: 'test-project',
      models: new Map([
        [
          'main',
          {
            name: 'main',
            variables: new Map([
              ['some_var', someVar],
              ['mod', modVar],
            ]),
            views: [makeView()],
            loopMetadata: [],
            groups: [],
          },
        ],
        ['sub', { name: 'sub', variables: new Map(), views: [], loopMetadata: [], groups: [] }],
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
    // History exists, so undo/redo gating is observable (not vacuously off).
    canUndo: true,
    canRedo: true,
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

const viewOnlyLabel = 'View only';

describe('Editor readOnlyMode capability gate', () => {
  // Every way the Editor can change project content goes through one of these
  // controller methods: diagram edits, model-only edits, and undo/redo.
  let mutationSpies: {
    enqueueEnginePatch: ReturnType<typeof rs.spyOn>;
    enqueueModelEdit: ReturnType<typeof rs.spyOn>;
    undoRedo: ReturnType<typeof rs.spyOn>;
  };
  let setViewportSpy: ReturnType<typeof rs.spyOn>;

  beforeEach(() => {
    standIn.diagram.props = undefined;
    variableDetailsProps = undefined;
    moduleDetailsProps = undefined;
    variableDetailsMounts = 0;
    drawerProps = undefined;
    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockReturnValue(makeSnapshot());
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'dispose').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'subscribe').mockReturnValue(() => {});
    mutationSpies = {
      enqueueEnginePatch: rs.spyOn(ProjectController.prototype, 'enqueueEnginePatch').mockResolvedValue(true),
      enqueueModelEdit: rs.spyOn(ProjectController.prototype, 'enqueueModelEdit').mockResolvedValue(true),
      undoRedo: rs.spyOn(ProjectController.prototype, 'undoRedo').mockImplementation(() => {}),
    };
    setViewportSpy = rs.spyOn(ProjectController.prototype, 'setViewport').mockImplementation(() => {});
  });

  afterEach(() => {
    rs.restoreAllMocks();
  });

  // The document-level shortcut listener only acts for the instance that most
  // recently saw pointer/focus activity inside it (editor-key-scope.ts); these
  // tests select by the diagram's callback rather than real pointer events, so
  // press inside the root once, as the user's click would have.
  async function renderEditor(props: EditorProps = makeProps()): Promise<RenderResult> {
    const result = render(React.createElement(Editor, props));
    await standIn.drawn();
    fireEvent.pointerDown(result.container.firstElementChild as HTMLElement);
    fireEvent.pointerUp(result.container.firstElementChild as HTMLElement);
    return result;
  }

  function expectNoMutations(): void {
    expect(mutationSpies.enqueueEnginePatch).not.toHaveBeenCalled();
    expect(mutationSpies.enqueueModelEdit).not.toHaveBeenCalled();
    expect(mutationSpies.undoRedo).not.toHaveBeenCalled();
  }

  /** Every key that changes something. */
  async function pressEveryKey(): Promise<void> {
    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
      fireEvent.keyDown(document, { key: 'z', ctrlKey: true });
      fireEvent.keyDown(document, { key: 'z', ctrlKey: true, shiftKey: true });
      fireEvent.keyDown(document, { key: 'y', ctrlKey: true });
    });
  }

  it('editable mode reaches the controller (spy sanity check)', async () => {
    await renderEditor();
    act(() => standIn.diagram.props!.onSetSelection(new Set([9])));
    fireEvent.keyDown(document, { key: 'Delete' });
    expect(mutationSpies.enqueueEnginePatch).toHaveBeenCalled();

    // Model-only edits, probed through the drawer.
    await act(async () => {
      drawerProps!.onSimSpecCommit('startTime', 1900);
    });
    expect(mutationSpies.enqueueModelEdit).toHaveBeenCalled();

    await act(async () => {
      fireEvent.keyDown(document, { key: 'z', ctrlKey: true });
    });
    // No panel is open, so there is no draft to queue the undo behind.
    expect(mutationSpies.undoRedo).toHaveBeenCalledWith('undo', { afterQueuedEdits: false });
  });

  // The panel handlers resolve whether the edit landed (a panel falls back to
  // committed text on false). A submission identical to the latest pending one
  // is not enqueued again, and must resolve as that one does, whichever way
  // it goes.
  for (const outcome of [false, true]) {
    it(`an identical submission while one is pending resolves as the pending one does (${outcome})`, async () => {
      let settle!: (landed: boolean) => void;
      mutationSpies.enqueueModelEdit.mockImplementation(
        () =>
          new Promise<boolean>((resolve) => {
            settle = resolve;
          }),
      );
      await renderEditor();
      act(() => {
        standIn.diagram.props!.onSetSelection(new Set([9]));
        standIn.diagram.props!.onShowVariableDetails();
      });
      const first = variableDetailsProps!.onEquationChange('some_var', undefined, 'widgets', undefined);
      const second = variableDetailsProps!.onEquationChange('some_var', undefined, 'widgets', undefined);
      expect(mutationSpies.enqueueModelEdit).toHaveBeenCalledTimes(1);
      await act(async () => {
        settle(outcome);
        await Promise.resolve();
      });
      expect(await first).toBe(outcome);
      expect(await second).toBe(outcome);
    });
  }

  it('no key reaches the controller in readOnlyMode', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    // With something selected to delete: selection itself stays live.
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
    });
    await pressEveryKey();
    expectNoMutations();
  });

  // The two tests below probe the DEFENSE-IN-DEPTH guards inside the Editor's
  // op-building handlers: the Editor hands its REAL handlers to the details
  // panels and drawer even in read-only mode (the panels render them inert).
  // Removing any internal isReadOnly()/readOnlyMode guard makes one of these fail.

  it('the variable-panel and sim-spec handlers are themselves inert in readOnlyMode', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
      standIn.diagram.props!.onShowVariableDetails();
    });
    expect(variableDetailsProps).toBeDefined();
    expect(drawerProps).toBeDefined();

    const gf: GraphicalFunction = {
      kind: 'continuous',
      xScale: { min: 0, max: 1 },
      yScale: { min: 0, max: 1 },
      xPoints: undefined,
      yPoints: [0, 1],
    };
    await act(async () => {
      void variableDetailsProps!.onEquationChange('some_var', '2', 'widgets', 'docs');
      void variableDetailsProps!.onTableChange('some_var', gf);
      drawerProps!.onSimSpecCommit('startTime', 1900);
      drawerProps!.onSimSpecCommit('timeUnits', 'months');
    });
    expectNoMutations();
  });

  it('the module-panel handlers are themselves inert in readOnlyMode', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([11]));
      standIn.diagram.props!.onShowVariableDetails();
    });
    expect(moduleDetailsProps).toBeDefined();
    expect(moduleDetailsProps!.readOnly).toBe(true);

    await act(async () => {
      void moduleDetailsProps!.onModelReferenceChange('mod', 'sub');
      void moduleDetailsProps!.onUnitsDocsChange('mod', 'widgets', 'docs');
      void moduleDetailsProps!.onReferencesChange('mod', [{ src: 'some_var', dst: 'mod·input' }]);
      void moduleDetailsProps!.onCreateModel('mod');
      void moduleDetailsProps!.onDuplicateModel('mod', 'sub');
    });
    expectNoMutations();
  });

  it('the diagram is told it is read-only and gets no creation tool', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    expect(standIn.diagram.props!.readOnly).toBe(true);
    expect(standIn.diagram.props!.selectedTool).toBeUndefined();
  });

  it('selection and pan/zoom stay live in readOnlyMode', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
    });
    expect(standIn.diagram.props!.selection.has(9)).toBe(true);

    await act(async () => {
      void standIn.diagram.props!.onViewBoxChange({ x: 5, y: 5, width: 800, height: 600 }, 1.5);
    });
    // Viewport updates are view-only (never recorded in undo history, and the
    // host's save is a no-op), so panning a read-only project is allowed.
    expect(setViewportSpy).toHaveBeenCalled();
    expectNoMutations();
  });

  it('hides the SpeedDial toolbar and the UndoRedoBar in readOnlyMode', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    expect(screen.queryByLabelText('dial-fab')).toBeNull();
    expect(screen.queryByLabelText('Undo')).toBeNull();
    expect(screen.queryByLabelText('Redo')).toBeNull();
  });

  it('shows the SpeedDial toolbar and the UndoRedoBar when editable', async () => {
    await renderEditor();
    expect(screen.queryByLabelText('dial-fab')).not.toBeNull();
    expect(screen.queryByLabelText('Undo')).not.toBeNull();
  });

  it('opening the details panel for inspection still works, rendered read-only', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
      standIn.diagram.props!.onShowVariableDetails();
    });
    expect(screen.queryByTestId('variable-details')).not.toBeNull();
    expect(variableDetailsProps!.readOnly).toBe(true);
  });

  it('the drawer receives readOnly (sim-specs) but keeps the download affordance', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    expect(drawerProps).toBeDefined();
    expect(drawerProps!.readOnly).toBe(true);
    expect(typeof drawerProps!.onDownloadXmile).toBe('function');
  });

  it('shows the persistent "View only" pill instead of the transient toast', async () => {
    await renderEditor(makeProps({ readOnlyMode: true }));
    const pill = screen.queryByText(viewOnlyLabel);
    expect(pill).not.toBeNull();
    // role="status" makes the pill a polite live region, so a mid-session flip
    // to read-only is announced to assistive tech; the aria-label carries the
    // full explanation so it is not tooltip-only.
    expect(pill!.getAttribute('role')).toBe('status');
    expect(pill!.getAttribute('aria-label')).toBeTruthy();
    expect(screen.queryByText(/read-only version/i)).toBeNull();
  });

  it('shows no pill when editable', async () => {
    await renderEditor();
    expect(screen.queryByText(viewOnlyLabel)).toBeNull();
  });
});

describe('Editor readOnlyMode flips (both directions)', () => {
  beforeEach(() => {
    standIn.diagram.props = undefined;
    variableDetailsProps = undefined;
    moduleDetailsProps = undefined;
    variableDetailsMounts = 0;
    drawerProps = undefined;
    rs.spyOn(ProjectController.prototype, 'getSnapshot').mockReturnValue(makeSnapshot());
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'dispose').mockResolvedValue(undefined);
    rs.spyOn(ProjectController.prototype, 'subscribe').mockReturnValue(() => {});
    rs.spyOn(ProjectController.prototype, 'enqueueEnginePatch').mockResolvedValue(true);
    rs.spyOn(ProjectController.prototype, 'enqueueModelEdit').mockResolvedValue(true);
    rs.spyOn(ProjectController.prototype, 'undoRedo').mockImplementation(() => {});
    rs.spyOn(ProjectController.prototype, 'setViewport').mockImplementation(() => {});
  });

  afterEach(() => {
    rs.restoreAllMocks();
  });

  // Presses inside the root once so the document-level shortcut listener
  // treats this as the active instance (see the note on the other renderEditor).
  async function renderEditor(props: EditorProps): Promise<RenderResult> {
    const result = render(React.createElement(Editor, props));
    await standIn.drawn();
    fireEvent.pointerDown(result.container.firstElementChild as HTMLElement);
    fireEvent.pointerUp(result.container.firstElementChild as HTMLElement);
    return result;
  }

  function setReadOnly(result: RenderResult, readOnlyMode: boolean): void {
    act(() => {
      result.rerender(React.createElement(Editor, makeProps({ readOnlyMode })));
    });
  }

  const toolSelected = (title: string): boolean =>
    screen.getByLabelText(title).getAttribute('data-selected') === 'true';

  it('read-only -> editable: pill disappears, affordances appear, no stale toast', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: true }));
    expect(screen.queryByText(viewOnlyLabel)).not.toBeNull();
    expect(screen.queryByLabelText('dial-fab')).toBeNull();

    setReadOnly(result, false);
    expect(screen.queryByText(viewOnlyLabel)).toBeNull();
    expect(screen.queryByText(/read-only version/i)).toBeNull();
    expect(screen.queryByLabelText('dial-fab')).not.toBeNull();
    expect(screen.queryByLabelText('Undo')).not.toBeNull();
    expect(standIn.diagram.props!.readOnly).toBe(false);
  });

  it('editable -> read-only: pill appears, tools go immediately', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: false }));
    expect(screen.queryByText(viewOnlyLabel)).toBeNull();

    setReadOnly(result, true);
    expect(screen.queryByText(viewOnlyLabel)).not.toBeNull();
    expect(screen.queryByLabelText('dial-fab')).toBeNull();
    expect(standIn.diagram.props!.readOnly).toBe(true);
    expect(standIn.diagram.props!.selectedTool).toBeUndefined();
  });

  it('an armed creation tool is disarmed by the flip and does not re-arm on flipping back', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: false }));
    fireEvent.click(screen.getByLabelText('dial-fab'));
    fireEvent.click(screen.getByLabelText('Flow'));
    expect(toolSelected('Flow')).toBe(true);
    expect(standIn.diagram.props!.selectedTool).toBe('flow');

    setReadOnly(result, true);
    expect(standIn.diagram.props!.selectedTool).toBeUndefined();

    setReadOnly(result, false);
    expect(toolSelected('Flow')).toBe(false);
    expect(standIn.diagram.props!.selectedTool).toBeUndefined();
  });

  it('selection is preserved across a flip to read-only', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: false }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
    });
    setReadOnly(result, true);
    expect(standIn.diagram.props!.selection.has(9)).toBe(true);
  });

  it('an open details panel remounts read-only on the flip (in-flight edits discarded)', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: false }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
      standIn.diagram.props!.onShowVariableDetails();
    });
    expect(variableDetailsMounts).toBe(1);
    expect(variableDetailsProps!.readOnly).toBe(false);

    setReadOnly(result, true);
    // The panel stays open for inspection but REMOUNTS (key change), so its
    // Slate editors re-seed from the committed model -- any in-flight typed
    // text is deterministically discarded, not silently half-kept.
    expect(variableDetailsMounts).toBe(2);
    expect(variableDetailsProps!.readOnly).toBe(true);
  });

  it('keyboard delete works again after flipping back to editable', async () => {
    const result = await renderEditor(makeProps({ readOnlyMode: true }));
    act(() => {
      standIn.diagram.props!.onSetSelection(new Set([9]));
    });
    const enqueueEnginePatch = ProjectController.prototype.enqueueEnginePatch as unknown as ReturnType<typeof rs.fn>;
    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });
    expect(enqueueEnginePatch).not.toHaveBeenCalled();

    setReadOnly(result, false);
    await act(async () => {
      fireEvent.keyDown(document, { key: 'Delete' });
    });
    expect(enqueueEnginePatch).toHaveBeenCalled();
  });
});
