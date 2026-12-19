// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A diagram drawn from a scene and a drag's frames, against the real engine:
 * after every edit, what is drawn is what a scene built afresh draws.
 */

import { describe, it, expect, beforeAll } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { Project } from '@simlin/engine';
import { DiagramDocument, type Press, type Tool } from '@simlin/engine/diagram-document';
import type { SceneElement } from '@simlin/engine/scene';

import { Picture } from '../scene-canvas/picture';
import { loadEngine } from './support/engine';

const repo = path.join(__dirname, '..', '..', '..');
const MODELS = [
  'default_projects/fishbanks/model.xmile',
  'default_projects/population/model.xmile',
  'test/arrays1/arrays.stmx',
];

const middle = ({ shapes }: SceneElement): { x: number; y: number } | undefined => {
  const shape = shapes[shapes.length === 3 ? 1 : 0];
  if (shape?.type === 'circle') {
    return { x: shape.cx, y: shape.cy };
  }
  return shape?.type === 'rect' ? { x: shape.x + shape.width / 2, y: shape.y + shape.height / 2 } : undefined;
};

const drawn = (picture: Picture): SceneElement[] => [...picture.elements()];

describe('Picture', () => {
  beforeAll(async () => {
    await loadEngine();
  });

  async function open(file: string): Promise<DiagramDocument> {
    const project = await Project.open(fs.readFileSync(path.join(repo, file)));
    const stored = await project.serializeProtobuf();
    await project.dispose();
    return DiagramDocument.open(stored);
  }

  const press = (document: DiagramDocument, x: number, y: number, tool?: Tool): Press => ({
    x,
    y,
    hit: document.hitTest('main', x, y, 4),
    tool,
    selection: [],
    toggle: false,
    pointer: 'mouse',
    targetSlop: 4,
  });

  for (const file of MODELS) {
    it(`draws what a fresh scene draws after every drag of ${path.basename(path.dirname(file))}`, async () => {
      const document = await open(file);
      const picture = new Picture();
      picture.replace(document.scene('main'));
      expect(drawn(picture)).toEqual(document.scene('main').elements);

      const places = drawn(picture)
        .map(middle)
        .filter((p) => p !== undefined);
      const names = drawn(picture)
        .filter((el) => el.label !== null)
        .map((el) => ({ x: el.label!.lines[0].x, y: el.label!.lines[0].y - 3 }));
      const drags: Array<[{ x: number; y: number }, { x: number; y: number }, Tool | undefined]> = [];
      places.forEach((from, i) => {
        // The plain drag last: it takes the element away from here.
        for (const tool of ['link', 'flow', undefined] as const) {
          drags.push([
            from,
            tool === undefined ? { x: from.x + 37, y: from.y - 23 } : places[(i + 5) % places.length],
            tool,
          ]);
        }
        drags.push([from, { x: from.x + 300, y: from.y + 200 }, 'aux']);
      });
      names.forEach((from, i) => drags.push([from, { x: from.x + (i % 2 ? 60 : -60), y: from.y }, undefined]));

      let edits = 0;
      const kinds = new Set<string>();
      for (const [from, to, tool] of drags) {
        const drag = document.drag('main', press(document, from.x, from.y, tool));
        if (drag === undefined) {
          continue;
        }
        const before = drawn(picture);
        for (const part of [0.3, 1]) {
          const frame = drag.frame(from.x + (to.x - from.x) * part, from.y + (to.y - from.y) * part);
          picture.show(frame);
          kinds.add(frame.kind ?? 'none');
        }
        const outcome = drag.release(to.x, to.y);
        drag.dispose();
        if (outcome.commit === 'edit') {
          document.apply(outcome.patch!);
          picture.keep();
          expect(drawn(picture)).toEqual(document.scene('main').elements);
          edits++;
        } else {
          picture.clear();
          expect(drawn(picture)).toEqual(before);
        }
      }
      document.dispose();
      // So the comparison was not of nothing.
      expect(edits).toBeGreaterThan(5);
      const everywhere = ['moveSelection', 'label', 'createLink', 'createElement'];
      const hasStock = drawn(picture).some((el) => el.kind === 'stock');
      expect([...kinds]).toEqual(expect.arrayContaining(hasStock ? [...everywhere, 'createFlow'] : everywhere));
    });
  }

  const element = (uid: number, layer: number): SceneElement => ({
    uid,
    kind: 'aux',
    layer,
    ident: `v${uid}`,
    isArrayed: false,
    bounds: { left: 0, top: 0, right: 1, bottom: 1 },
    shapes: [],
    sparkline: null,
    label: null,
  });

  it('draws what a frame adds after its layer, and finds what is drawn', () => {
    const picture = new Picture();
    const scene = [element(1, 2), element(2, 4), element(3, 5)];
    picture.replace({ version: 1, modelName: 'main', contentBounds: null, elements: scene });
    const [moved, late, early] = [element(2, 4), element(9, 5), element(8, 2)];
    picture.show({ hidden: [1, 2], elements: [late, moved, early] });
    expect(drawn(picture)).toEqual([early, moved, scene[2], late]);
    expect([1, 2, 3, 8, 7].map((uid) => picture.get(uid))).toEqual([undefined, moved, scene[2], early, undefined]);
    // Each frame stands alone.
    picture.show({ hidden: [3], elements: [] });
    expect(drawn(picture)).toEqual([scene[0], scene[1]]);
    picture.clear();
    expect(drawn(picture)).toEqual(scene);
  });
});
