// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The editor sends a whole view back for every diagram edit, in a form that has
// no place for what a Vensim file says besides its diagram: each view's marker,
// the font, the fields of each sketch record. The engine keeps what the view
// does not say, so the stored project is the one it was wherever the edit did
// not reach. What the kept data is worth, a save as Vensim, is held in Rust
// (simlin-tests, mdl_saves_of_edits.rs).

import { afterEach, beforeAll, expect, it } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { type StockFlowView } from '@simlin/core/datamodel';

import { buildEditOps } from '../view-model-sync';
import { describeWithEngine, editorModel, loadEngine, type EngineModule, type EngineProject } from './support/engine';

const TEST_DIR = path.join(__dirname, '..', '..', '..', 'test');
// Several views and a font of the modeler's own; its arrows' arcs are angles of
// sixteen digits.
const MODEL = path.join(TEST_DIR, 'bobby', 'vdf', 'econ', 'mark2.mdl');

describeWithEngine('a Vensim model edited in the web app', () => {
  let engine: EngineModule;
  let project: EngineProject | undefined;

  beforeAll(async () => {
    engine = await loadEngine();
  });

  afterEach(async () => {
    await project?.dispose();
    project = undefined;
  });

  async function edit(change: (view: StockFlowView) => StockFlowView): Promise<{ before: Buffer; after: Buffer }> {
    project = await engine.Project.openVensim(fs.readFileSync(MODEL, 'utf8'));
    const before = Buffer.from(await project.serializeProtobuf());
    const model = await editorModel(project);
    const view = model.views[0];
    const ops = buildEditOps(model, view, change(view));
    await project.applyPatch({ models: [{ name: model.name, ops }] }, { allowErrors: true });
    return { before, after: Buffer.from(await project.serializeProtobuf()) };
  }

  it('is stored as it was when its diagram is sent back as it is', async () => {
    const { before, after } = await edit((view) => view);
    expect(after.equals(before)).toBe(true);
  });

  it('differs from what it was by one coordinate when one element moves', async () => {
    const { before, after } = await edit((view) => {
      const moved = view.elements.findIndex((element) => element.type === 'aux');
      return {
        ...view,
        elements: view.elements.map((element, i) =>
          i === moved && element.type === 'aux' ? { ...element, x: element.x + 10 } : element,
        ),
      };
    });
    expect(after.length).toBe(before.length);
    const differing = [...before.keys()].filter((i) => before[i] !== after[i]);
    // A coordinate is eight bytes.
    expect(differing.length).toBeGreaterThan(0);
    expect(differing[differing.length - 1] - differing[0]).toBeLessThan(8);
  });
});
