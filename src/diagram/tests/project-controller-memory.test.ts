// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// A project left open while it is edited must not hold more and more of the
// engine: wasm memory never shrinks, so whatever an edit keeps is gone until the
// page closes. The controller drives the real engine as the Editor does (an
// equation edit from the details panel, the LaTeX query the panel makes, the
// save, error, connector and simulation refreshes that follow, undo and redo) on
// World3, whose results are large enough that one kept simulation shows.

import { it, expect } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { getMemory } from '@simlin/engine/internal/wasm';

import { ProjectController, type EngineApi } from '../project-controller';
import { describeWithEngine, loadEngine } from './support/engine';

const WORLD3 = path.join(__dirname, '..', '..', '..', 'test', 'metasd', 'WRLD3-03', 'wrld3-03.mdl');
const IDENT = 'life_expectancy_normal';

describeWithEngine('engine memory while a project is edited', () => {
  it('stays level over many edits', async () => {
    const engine = await loadEngine();
    const imported = await engine.Project.openVensim(fs.readFileSync(WORLD3));
    const data = await imported.serializeProtobuf();
    await imported.dispose();

    const errors: Error[] = [];
    const controller = new ProjectController({
      initialProjectVersion: 1,
      input: { format: 'protobuf', data },
      openProtobuf: (bytes) => engine.Project.openProtobuf(bytes) as unknown as Promise<EngineApi>,
      openJson: (json) => engine.Project.openJson(json) as unknown as Promise<EngineApi>,
      save: async (_project, version) => version + 1,
      onError: (err) => errors.push(err),
    });
    await controller.openInitialProject();
    await controller.whenIdle();

    const edit = async (equation: string): Promise<void> => {
      const landed = await controller.enqueueModelEdit({
        label: 'equation',
        buildPatch: () => ({
          models: [{ name: 'main', ops: [{ type: 'setEquation', payload: { ident: IDENT, equation } }] }],
        }),
      });
      expect(landed).toBe(true);
      await controller.query(async (project) => {
        const model = (await project.getModel('main')) as unknown as {
          getLatexEquation(ident: string): Promise<string | null>;
        };
        return model.getLatexEquation(IDENT);
      });
      await controller.whenIdle();
    };
    const undoRedo = async (direction: 'undo' | 'redo'): Promise<void> => {
      controller.undoRedo(direction);
      await controller.whenIdle();
    };
    const session = async (start: number, edits: number): Promise<void> => {
      for (let i = 0; i < edits; i++) {
        await edit(String(start + i));
      }
      await undoRedo('undo');
      await undoRedo('redo');
    };

    // The first edits grow the memory to what one edit and one undo need.
    await session(20, 6);
    const seriesBefore = controller.getSnapshot().data;
    // Many edits and no undo between them, which opens the project anew and lets
    // go of everything the edits left.
    const grownBy = async (edits: number): Promise<number> => {
      const before = getMemory().buffer.byteLength;
      await session(40, edits);
      return getMemory().buffer.byteLength - before;
    };
    const grown = [await grownBy(60), await grownBy(60)];
    // Each edit really ran the model.
    expect(controller.getSnapshot().data).not.toBe(seriesBefore);
    expect(errors).toEqual([]);
    // The allocator grows the memory by an eighth of it at a time (wasmalloc's
    // slices.rs), which is some 1 MiB here. One such step says nothing: it comes
    // wherever the last one happened to be full. Edits that each keep 20 KiB need one
    // in both rounds.
    expect(Math.min(...grown)).toBe(0);

    await controller.dispose();
  }, 60_000);
});
