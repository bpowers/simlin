// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The editor sends the elements that an edit changes, and the whole view when
// the window moves, in a form that has no place for what a Vensim file says
// besides its diagram: each view's marker, the font, the fields of each sketch
// record. The engine keeps what the view
// does not say, so the stored project is the one it was wherever the edit did
// not reach. What the kept data is worth, a save as Vensim, is held in Rust
// (simlin-tests, mdl_saves_of_edits.rs).

import { afterEach, beforeAll, expect, it } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { defined } from '@simlin/core/common';
import {
  stockFlowViewToJson,
  type AuxViewElement,
  type LinkViewElement,
  type StockFlowView,
} from '@simlin/core/datamodel';
import type { JsonProjectPatch } from '@simlin/engine';

import { describeWithEngine, editorModel, loadEngine, type EngineModule, type EngineProject } from './support/engine';
import { patchTo } from './support/view-edit';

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

  async function edit(
    change: (view: StockFlowView) => StockFlowView,
    patch: (view: StockFlowView, next: StockFlowView) => JsonProjectPatch = (view, next) => patchTo('main', view, next),
  ): Promise<{ before: Buffer; after: Buffer }> {
    project = await engine.Project.openVensim(fs.readFileSync(MODEL, 'utf8'));
    const before = Buffer.from(await project.serializeProtobuf());
    const view = (await editorModel(project)).views[0];
    await project.applyPatch(patch(view, change(view)), { allowErrors: true });
    return { before, after: Buffer.from(await project.serializeProtobuf()) };
  }

  it('is stored as it was when its diagram is sent back as it is', async () => {
    const whole = (_: StockFlowView, view: StockFlowView): JsonProjectPatch => ({
      models: [{ name: 'main', ops: [{ type: 'upsertView', payload: { index: 0, view: stockFlowViewToJson(view) } }] }],
    });
    const { before, after } = await edit((view) => view, whole);
    expect(after.equals(before)).toBe(true);
  });

  // Each of the file's views is a run of the list that its marker begins, and a
  // save as Vensim writes an element in the view whose run it is in.
  it('keeps a new variable and its arrow in the view they are drawn in', async () => {
    let source: AuxViewElement | undefined;
    const { after } = await edit((view) => {
      source = view.elements.find((element) => element.type === 'aux');
      const { x, y, uid: fromUid } = defined(source);
      const uid = view.nextUid;
      const drawn: AuxViewElement = {
        ...defined(source),
        uid,
        name: 'zz_added',
        ident: 'zz_added',
        x: x + 30,
        y: y + 20,
      };
      const arrow: LinkViewElement = {
        type: 'link',
        uid: uid + 1,
        fromUid,
        toUid: uid,
        arc: 0,
        isStraight: true,
        multiPoint: undefined,
        polarity: undefined,
      };
      return { ...view, nextUid: uid + 2, elements: [...view.elements, drawn, arrow] };
    });
    await project?.dispose();
    project = await engine.Project.openProtobuf(after);
    const { elements } = (await editorModel(project)).views[0];
    const markers = [...elements.keys()].filter((i) => elements[i].type === 'group');
    expect(markers.length).toBe(2);
    const added = elements.findIndex((element) => element.type === 'aux' && element.ident === 'zz_added');
    const { uid } = elements[added];
    const arrow = elements.findIndex((element) => element.type === 'link' && element.toUid === uid);
    expect(elements.findIndex((element) => element.uid === source?.uid)).toBeLessThan(markers[1]);
    for (const at of [added, arrow]) {
      expect(at).toBeGreaterThan(markers[0]);
      expect(at).toBeLessThan(markers[1]);
    }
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
