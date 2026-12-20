// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { stockFlowViewToJson, type StockFlowView } from '@simlin/core/datamodel';
import type { JsonProjectPatch } from '@simlin/engine';

import type { ProjectController } from '../../project-controller';

/** The patch the engine plans to make a model's diagram into another: the elements that differ, and those that go. */
export function patchTo(modelName: string, from: StockFlowView, to: StockFlowView): JsonProjectPatch {
  const before = new Map(from.elements.map((element) => [element.uid, element]));
  const upsert = to.elements.filter((element) => before.get(element.uid) !== element);
  const kept = new Set(to.elements.map(({ uid }) => uid));
  const remove = [...before.keys()].filter((uid) => !kept.has(uid));
  const { elements } = stockFlowViewToJson({ ...to, elements: upsert });
  return {
    models: [{ name: modelName, ops: [{ type: 'editView', payload: { index: 0, upsert: elements, remove } }] }],
  };
}

/** Makes the shown diagram of a model into another by one edit, and says whether it landed. */
export function editView(
  controller: ProjectController,
  label: string,
  next: StockFlowView,
  modelName: string = controller.getModelName(),
): Promise<boolean> {
  const shown = controller.getSnapshot().project!.models.get(modelName)!.views[0];
  return controller.enqueueEnginePatch({ label, modelName, patch: patchTo(modelName, shown, next) });
}
