// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Variables whose names take the engine's name rule to its corners, in the
// Editor on the REAL WASM engine: a period (C-LEARN's "Goal 1.5 for
// Temperature"), a line break as Stella and as Vensim store it, and a run of
// underscores. Each file opens through the engine's own reader, so its diagram
// spells the names as that reader does.
//
// For each, the variable must be found from its diagram element (the Editor
// shows its results and its errors there), and a rename must reach the engine
// and leave the model running. The Canvas is mocked, and renames through the
// call the Canvas makes; canvas-gestures-elements.test.tsx covers that call.
// Editing the fields of such a variable is a row of
// editor-panel-edits-engine.test.ts.

import { it, expect, beforeAll, afterEach, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import * as React from 'react';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';

import { isNamedViewElement, type NamedViewElement, type Variable } from '@simlin/core/datamodel';

import type { CanvasProps } from '../drawing/Canvas';
import { displayName, sanitizeLabelInput, searchableName } from '../drawing/common';
import { ProjectController } from '../project-controller';
import { describeWithEngine, loadEngine, type EngineModule, type EngineProject } from './support/engine';

let canvasProps: CanvasProps | undefined;
rs.mock('../drawing/Canvas', () => ({
  __esModule: true,
  Canvas: (p: CanvasProps) => {
    canvasProps = p;
    return null;
  },
  inCreationUid: -2,
}));

import { Editor, type EditorProps } from '../Editor';

const MODELS = path.join(__dirname, '..', '..', '..', 'test');
const model = (file: string): Uint8Array => fs.readFileSync(path.join(MODELS, file));

// As in test/test-models/tests/special_characters, which has an equation the
// engine refuses and so no results to show.
const VENSIM_LINE_BREAK = String.raw`{UTF-8}
"Aux with \n Newline Character"= 67 ~ ~ |
INITIAL TIME  = 0 ~ Month ~ |
FINAL TIME  = 3 ~ Month ~ |
TIME STEP  = 1 ~ Month ~ |
SAVEPER  = 1 ~ Month ~ |
\\\---/// Sketch information - do not modify anything except names
V300  Do not put anything below this section - it will be ignored
*View 1
$192-192-192,0,Times New Roman|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|72,72,100,0
10,1,"Aux with \n Newline Character",434,190,58,21,8,131,0,0,0,0,0,0
///---\\\
`;

const ROWS: ReadonlyArray<{
  what: string;
  open: (engine: EngineModule) => Promise<EngineProject>;
  // The variable's name to the engine, before and after the rename.
  known: string;
  typed: string;
  renamed: string;
}> = [
  {
    what: 'a period, in a Vensim model',
    open: (e) => e.Project.openVensim(model('xmutil_test_models/C-LEARN v77 for Vensim.mdl')),
    known: 'goal_1\u{2024}5_for_temperature',
    typed: '"Goal 2.5 for Temperature"',
    renamed: 'goal_2\u{2024}5_for_temperature',
  },
  {
    what: 'a period, renamed to a name typed without quotes',
    open: (e) => e.Project.openVensim(model('xmutil_test_models/C-LEARN v77 for Vensim.mdl')),
    known: 'goal_1\u{2024}5_for_temperature',
    typed: 'Goal 2.5 for Temperature',
    renamed: 'goal_2\u{2024}5_for_temperature',
  },
  {
    what: 'a line break, in a Stella model',
    open: (e) => e.Project.open(model('test-models/tests/special_characters_xmile/test_special_variable_names.stmx')),
    known: 'stock_with_newline_character',
    typed: 'Stock 2',
    renamed: 'stock_2',
  },
  {
    what: 'a line break, in a Vensim model',
    open: (e) => e.Project.openVensim(VENSIM_LINE_BREAK),
    known: 'aux_with___newline_character',
    typed: 'Aux 2',
    renamed: 'aux_2',
  },
  {
    what: 'a run of underscores',
    open: (e) =>
      e.Project.openJson(
        JSON.stringify({
          name: 'runs',
          simSpecs: { startTime: 0, endTime: 3, dt: '1' },
          models: [
            {
              name: 'main',
              auxiliaries: [
                { name: 'gap__here', equation: '3' },
                { name: 'user', equation: 'gap__here * 2' },
              ],
              views: [{ elements: [{ type: 'aux', uid: 1, name: 'gap__here', x: 0, y: 0 }] }],
            },
          ],
        }),
      ),
    known: 'gap__here',
    typed: 'gap',
    renamed: 'gap',
  },
];

describeWithEngine('names at the corners of the rule, in the Editor', () => {
  let engine: EngineModule;
  beforeAll(async () => {
    engine = await loadEngine();
  });

  afterEach(async () => {
    cleanup();
    rs.restoreAllMocks();
    canvasProps = undefined;
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  for (const { what, open, known, typed, renamed } of ROWS) {
    it(
      what,
      async () => {
        const project = await open(engine);
        const data = await project.serializeProtobuf();
        await project.dispose();

        const controllers: ProjectController[] = [];
        const openInitial = ProjectController.prototype.openInitialProject;
        rs.spyOn(ProjectController.prototype, 'openInitialProject').mockImplementation(function (
          this: ProjectController,
        ) {
          controllers.push(this);
          return openInitial.call(this);
        });
        act(() => {
          render(
            React.createElement(Editor, {
              inputFormat: 'protobuf',
              initialProjectBinary: data,
              initialProjectVersion: 1,
              oldDiagramEditor: true,
              name: 'names',
              onSave: async () => 1,
            } as EditorProps),
          );
        });
        const controller = controllers[0];
        const settle = async (): Promise<void> => {
          for (let i = 0; i < 3; i++) {
            await act(async () => {
              await controller.whenIdle();
              await new Promise((resolve) => setTimeout(resolve, 0));
            });
          }
        };
        const knownNames = async (): Promise<readonly string[]> =>
          (await controller.query(async (e) =>
            (await (e as unknown as EngineProject).getModel('main')).getVarNames(),
          ))!;
        // What the Canvas draws: an element, and the variable it finds for it.
        const drawn = (ident: string): { element: NamedViewElement; variable: Variable | undefined } => {
          const element = canvasProps!.view.elements.filter(isNamedViewElement).find((el) => el.ident === ident);
          expect(element, `an element for ${ident}`).toBeDefined();
          return { element: element!, variable: canvasProps!.model.variables.get(element!.ident) };
        };
        await settle();
        const simulates = controller.getSnapshot().status;

        expect(await knownNames()).toContain(known);
        const before = drawn(known);
        expect(before.variable?.data?.length).toBeGreaterThan(0);

        // Opening the label and closing it as it was changes nothing: no edit, so
        // nothing to undo.
        const label = displayName(before.element.name);
        expect(label).not.toContain('"');
        const shown = canvasProps!.view;
        let refusal: unknown;
        act(() => {
          refusal = canvasProps!.onRenameVariable(before.element.name, sanitizeLabelInput(label));
        });
        await settle();
        expect(refusal).toBeUndefined();
        expect(canvasProps!.view).toBe(shown);
        expect(controller.canUndo()).toBe(false);

        // The search box offers the name without its quotes, and finds it by that.
        const offered = searchableName(before.element.name);
        expect(offered).not.toContain('"');
        act(() => {
          fireEvent.change(screen.getByRole('combobox'), { target: { value: offered } });
        });
        act(() => {
          fireEvent.click(screen.getAllByRole('option').find((option) => option.textContent === offered)!);
        });
        expect([...canvasProps!.selection]).toEqual([before.element.uid]);

        act(() => {
          refusal = canvasProps!.onRenameVariable(before.element.name, typed);
        });
        await settle();
        expect(refusal).toBeUndefined();
        expect(await knownNames()).toContain(renamed);
        expect(await knownNames()).not.toContain(known);
        expect(drawn(renamed).variable?.data?.length).toBeGreaterThan(0);
        expect(controller.getSnapshot().status).toBe(simulates);
        expect(simulates).toBe('ok');

        // An equation the engine refuses marks the element it belongs to.
        await act(async () => {
          await controller.enqueueModelEdit({
            label: 'equation',
            buildPatch: () => ({
              models: [
                { name: 'main', ops: [{ type: 'setEquation', payload: { ident: renamed, equation: 'no_such_name' } }] },
              ],
            }),
          });
        });
        await settle();
        expect(drawn(renamed).variable?.errors?.length).toBeGreaterThan(0);
        expect(document.querySelectorAll('[id="client-snackbar"]')).toHaveLength(0);
      },
      20_000,
    );
  }
});
