// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * DirectBackend: calls WASM functions directly (no Worker).
 *
 * Used by Node.js and as the internal implementation for WorkerServer.
 * Maps opaque integer handles to WASM pointers.
 */

import { EngineBackend, ProjectHandle, ModelHandle, SimHandle, SimResults } from './backend';
import {
  simlin_project_open_protobuf,
  simlin_project_open_json,
  simlin_project_unref,
  simlin_project_get_model_count,
  simlin_project_get_model_names,
  simlin_project_get_model,
  simlin_project_serialize_protobuf,
  simlin_project_serialize_json,
  simlin_project_is_simulatable,
  simlin_project_get_errors,
  simlin_project_apply_patch,
} from './internal/project';
import {
  simlin_project_open_xmile,
  simlin_project_open_vensim,
  simlin_project_serialize_xmile,
  simlin_project_save_into,
  simlin_project_render_scene,
  simlin_project_render_svg,
  simlin_project_render_png,
} from './internal/import-export';
import {
  simlin_model_unref,
  simlin_model_get_name,
  simlin_model_get_incoming_links,
  simlin_model_get_links as simlin_model_get_links_fn,
  simlin_model_get_latex_equation,
  simlin_model_get_var_names,
  simlin_model_get_var_json,
  simlin_model_get_sim_specs_json,
} from './internal/model';
import {
  simlin_sim_new,
  simlin_sim_unref,
  simlin_sim_run_to,
  simlin_sim_run_to_end,
  simlin_sim_reset,
  simlin_sim_get_stepcount,
  simlin_sim_get_value,
  simlin_sim_set_value,
  simlin_sim_get_series,
  simlin_sim_get_var_names as simlin_sim_get_var_names_fn,
} from './internal/sim';
import {
  simlin_analyze_get_loops,
  simlin_analyze_get_loops_runtime,
  simlin_analyze_get_links,
  readLoops,
  readLinks,
  simlin_free_loops,
  simlin_free_links,
} from './internal/analysis';
import { SimlinError, readAllErrorDetails, simlin_error_free } from './internal/error';
import { generateFor, takeBackGenerated } from './internal/generated';
import {
  SimlinProjectPtr,
  SimlinModelPtr,
  SimlinSimPtr,
  SimlinErrorKind,
  SimlinJsonFormat,
  SimlinLinkPolarity,
  SimlinSaveFormat,
  ErrorDetail,
  Loop as LowLevelLoop,
} from './internal/types';
import { Loop, LoopList, Link, LoopPolarity, LinkPolarity, SavedFile } from './types';
import { JsonProjectPatch } from './json-types';
import {
  configureWasm as wasmConfigureWasm,
  ensureInitialized,
  isInitialized,
  reset as wasmReset,
  WasmConfig,
  WasmSourceProvider,
} from '@simlin/engine/internal/wasm';

function convertLinkPolarity(raw: SimlinLinkPolarity): LinkPolarity {
  switch (raw) {
    case SimlinLinkPolarity.Positive:
      return LinkPolarity.Positive;
    case SimlinLinkPolarity.Negative:
      return LinkPolarity.Negative;
    case SimlinLinkPolarity.Unknown:
      return LinkPolarity.Unknown;
    default:
      throw new Error(`Invalid link polarity value: ${raw}`);
  }
}

function convertLoop({ score, relativeScore, ...loop }: LowLevelLoop): Loop {
  return {
    ...loop,
    polarity: loop.polarity as unknown as LoopPolarity,
    score: score ?? undefined,
    relativeScore: relativeScore ?? undefined,
    elements: loop.elements.map(convertLoop),
  };
}

/**
 * Convert loops read from WASM memory to the public types.
 * Frees the native loops pointer after reading.
 */
function convertLoops(loopsPtr: number): LoopList {
  try {
    const list = readLoops(loopsPtr);
    return { ...list, loops: list.loops.map(convertLoop) };
  } finally {
    simlin_free_loops(loopsPtr);
  }
}

function convertLinks(linksPtr: number): Link[] {
  try {
    const { links, scoredEvery } = readLinks(linksPtr);
    return links.map((link) => ({
      from: link.from,
      to: link.to,
      polarity: convertLinkPolarity(link.polarity),
      score: link.score ?? undefined,
      relativeScore: link.relativeScore ?? undefined,
      scoredInputCount: link.scoredInputCount,
      scoredEvery,
    }));
  } finally {
    simlin_free_links(linksPtr);
  }
}

type HandleKind = 'project' | 'model' | 'sim';

type HandleEntry = {
  kind: HandleKind;
  ptr: number;
  disposed: boolean;
  // For model/sim handles, track which project they belong to
  projectHandle?: number;
};

export class DirectBackend implements EngineBackend {
  private _nextHandle = 1;
  private _handles = new Map<number, HandleEntry>();
  private _projectChildren = new Map<number, Set<number>>();

  private allocHandle(kind: HandleKind, ptr: number, projectHandle?: number): number {
    const handle = this._nextHandle++;
    this._handles.set(handle, { kind, ptr, disposed: false, projectHandle });
    if (kind === 'project') {
      this._projectChildren.set(handle, new Set());
    } else if (projectHandle !== undefined) {
      this._projectChildren.get(projectHandle)?.add(handle);
    }
    return handle;
  }

  private getEntry(handle: number, expectedKind: HandleKind): HandleEntry {
    const entry = this._handles.get(handle);
    if (!entry) {
      throw new Error(`Handle ${handle} does not exist`);
    }
    if (entry.disposed) {
      throw new Error(`Handle ${handle} has been disposed`);
    }
    if (entry.kind !== expectedKind) {
      throw new Error(`Handle ${handle} is a ${entry.kind}, expected ${expectedKind}`);
    }
    return entry;
  }

  private getProjectPtr(handle: ProjectHandle): SimlinProjectPtr {
    return this.getEntry(handle as number, 'project').ptr;
  }

  private getModelPtr(handle: ModelHandle): SimlinModelPtr {
    return this.getEntry(handle as number, 'model').ptr;
  }

  // Lifecycle

  async init(wasmSource?: WasmSourceProvider): Promise<void> {
    await ensureInitialized(wasmSource);
  }

  isInitialized(): boolean {
    return isInitialized();
  }

  reset(): void {
    // Dispose all active handles -- don't unref because wasmReset() invalidates all pointers
    for (const [, entry] of this._handles) {
      entry.disposed = true;
    }
    this._handles.clear();
    this._projectChildren.clear();
    this._nextHandle = 1;
    wasmReset();
  }

  configureWasm(config: WasmConfig): void {
    wasmConfigureWasm(config);
  }

  // Project open operations

  projectOpenXmile(data: Uint8Array): ProjectHandle {
    const ptr = simlin_project_open_xmile(data);
    return this.allocHandle('project', ptr) as ProjectHandle;
  }

  projectOpenProtobuf(data: Uint8Array): ProjectHandle {
    const ptr = simlin_project_open_protobuf(data);
    return this.allocHandle('project', ptr) as ProjectHandle;
  }

  projectOpenJson(data: Uint8Array, format: SimlinJsonFormat): ProjectHandle {
    const ptr = simlin_project_open_json(data, format);
    return this.allocHandle('project', ptr) as ProjectHandle;
  }

  projectOpenVensim(data: Uint8Array): ProjectHandle {
    const ptr = simlin_project_open_vensim(data);
    return this.allocHandle('project', ptr) as ProjectHandle;
  }

  // Project operations

  projectDispose(handle: ProjectHandle): void {
    const entry = this._handles.get(handle as number);
    if (!entry || entry.disposed) {
      return; // idempotent
    }
    // Dispose all child handles (models and sims) belonging to this project
    const children = this._projectChildren.get(handle as number);
    if (children) {
      for (const childHandle of children) {
        const childEntry = this._handles.get(childHandle);
        if (childEntry && !childEntry.disposed) {
          childEntry.disposed = true;
          if (childEntry.kind === 'sim') {
            simlin_sim_unref(childEntry.ptr);
          } else if (childEntry.kind === 'model') {
            simlin_model_unref(childEntry.ptr);
          }
        }
      }
      this._projectChildren.delete(handle as number);
    }
    entry.disposed = true;
    simlin_project_unref(entry.ptr);
    takeBackGenerated();
  }

  projectGetModelCount(handle: ProjectHandle): number {
    return simlin_project_get_model_count(this.getProjectPtr(handle));
  }

  projectGetModelNames(handle: ProjectHandle): string[] {
    return simlin_project_get_model_names(this.getProjectPtr(handle));
  }

  projectGetModel(handle: ProjectHandle, name: string | null): ModelHandle {
    const ptr = simlin_project_get_model(this.getProjectPtr(handle), name);
    return this.allocHandle('model', ptr, handle as number) as ModelHandle;
  }

  projectIsSimulatable(handle: ProjectHandle, modelName: string | null): boolean {
    return simlin_project_is_simulatable(this.getProjectPtr(handle), modelName);
  }

  projectSerializeProtobuf(handle: ProjectHandle): Uint8Array {
    return simlin_project_serialize_protobuf(this.getProjectPtr(handle));
  }

  projectSerializeJson(handle: ProjectHandle, format: SimlinJsonFormat, includeStdlib: boolean = false): Uint8Array {
    return simlin_project_serialize_json(this.getProjectPtr(handle), format, includeStdlib);
  }

  projectSerializeXmile(handle: ProjectHandle): Uint8Array {
    return simlin_project_serialize_xmile(this.getProjectPtr(handle));
  }

  projectSaveInto(handle: ProjectHandle, format: SimlinSaveFormat, original: Uint8Array): SavedFile {
    const { data, said } = simlin_project_save_into(this.getProjectPtr(handle), format, original);
    // libsimlin tells the one from the others by its kind.
    const isAnew = ({ kind }: ErrorDetail): boolean => kind === SimlinErrorKind.Project;
    const reason = ({ details, message }: ErrorDetail): string => details ?? message ?? '';
    return {
      data,
      writtenAnew: said.filter(isAnew).map(reason)[0],
      warnings: said.filter((detail) => !isAnew(detail)).map(reason),
    };
  }

  projectRenderSvg(handle: ProjectHandle, modelName: string): Uint8Array {
    return simlin_project_render_svg(this.getProjectPtr(handle), modelName);
  }

  projectRenderScene(handle: ProjectHandle, modelName: string): Uint8Array {
    return simlin_project_render_scene(this.getProjectPtr(handle), modelName);
  }

  projectRenderPng(handle: ProjectHandle, modelName: string, width: number, height: number): Uint8Array {
    return simlin_project_render_png(this.getProjectPtr(handle), modelName, width, height);
  }

  projectGetErrors(handle: ProjectHandle): ErrorDetail[] {
    const errPtr = simlin_project_get_errors(this.getProjectPtr(handle));
    if (errPtr === 0) {
      return [];
    }
    const details = readAllErrorDetails(errPtr);
    simlin_error_free(errPtr);
    return details;
  }

  projectApplyPatch(
    handle: ProjectHandle,
    patch: JsonProjectPatch,
    dryRun: boolean,
    allowErrors: boolean,
  ): ErrorDetail[] {
    const patchJson = JSON.stringify(patch);
    const patchBytes = new TextEncoder().encode(patchJson);

    const collectedPtr = simlin_project_apply_patch(this.getProjectPtr(handle), patchBytes, dryRun, allowErrors);

    if (collectedPtr === 0) {
      return [];
    }

    const details = readAllErrorDetails(collectedPtr);
    simlin_error_free(collectedPtr);
    return details;
  }

  // Model operations

  modelGetName(handle: ModelHandle): string {
    return simlin_model_get_name(this.getModelPtr(handle));
  }

  modelDispose(handle: ModelHandle): void {
    const entry = this._handles.get(handle as number);
    if (!entry || entry.disposed) {
      return; // idempotent
    }
    entry.disposed = true;
    if (entry.projectHandle !== undefined) {
      this._projectChildren.get(entry.projectHandle)?.delete(handle as number);
    }
    simlin_model_unref(entry.ptr);
  }

  modelGetIncomingLinks(handle: ModelHandle, varName: string): string[] {
    return simlin_model_get_incoming_links(this.getModelPtr(handle), varName);
  }

  modelGetIncomingLinksOf(handle: ModelHandle, varNames: readonly string[]): (string[] | null)[] {
    return varNames.map((name) => {
      try {
        return this.modelGetIncomingLinks(handle, name);
      } catch (e: unknown) {
        // The engine refusing a name says nothing of the others. Anything else,
        // a trap above all, is not about the name.
        if (e instanceof SimlinError) {
          return null;
        }
        throw e;
      }
    });
  }

  modelGetLinks(handle: ModelHandle): Link[] {
    const linksPtr = simlin_model_get_links_fn(this.getModelPtr(handle));
    return convertLinks(linksPtr);
  }

  modelGetLoops(handle: ModelHandle): LoopList {
    return convertLoops(simlin_analyze_get_loops(this.getModelPtr(handle)));
  }

  modelGetLatexEquation(handle: ModelHandle, ident: string): string | null {
    return simlin_model_get_latex_equation(this.getModelPtr(handle), ident);
  }

  modelGetVarJson(handle: ModelHandle, varName: string): Uint8Array {
    return simlin_model_get_var_json(this.getModelPtr(handle), varName);
  }

  modelGetVarNames(handle: ModelHandle, typeMask: number = 0, filter: string | null = null): string[] {
    return simlin_model_get_var_names(this.getModelPtr(handle), typeMask, filter);
  }

  modelGetSimSpecsJson(handle: ModelHandle): Uint8Array {
    return simlin_model_get_sim_specs_json(this.getModelPtr(handle));
  }

  // Sim operations

  simNew(modelHandle: ModelHandle): SimHandle {
    const modelEntry = this.getEntry(modelHandle as number, 'model');
    const ptr = simlin_sim_new(modelEntry.ptr);
    return this.allocHandle('sim', ptr, modelEntry.projectHandle) as SimHandle;
  }

  simDispose(handle: SimHandle): void {
    const entry = this._handles.get(handle as number);
    if (!entry || entry.disposed) {
      return; // idempotent
    }
    entry.disposed = true;
    if (entry.projectHandle !== undefined) {
      this._projectChildren.get(entry.projectHandle)?.delete(handle as number);
    }
    simlin_sim_unref(entry.ptr);
    takeBackGenerated();
  }

  private getSimPtr(handle: SimHandle): SimlinSimPtr {
    return this.getEntry(handle as number, 'sim').ptr;
  }

  simRunTo(handle: SimHandle, time: number): void {
    const ptr = this.getSimPtr(handle);
    generateFor(ptr);
    simlin_sim_run_to(ptr, time);
  }

  simRunToEnd(handle: SimHandle): void {
    const ptr = this.getSimPtr(handle);
    generateFor(ptr);
    simlin_sim_run_to_end(ptr);
  }

  simReset(handle: SimHandle): void {
    simlin_sim_reset(this.getSimPtr(handle));
  }

  simGetTime(handle: SimHandle): number {
    return simlin_sim_get_value(this.getSimPtr(handle), 'time');
  }

  simGetStepCount(handle: SimHandle): number {
    return simlin_sim_get_stepcount(this.getSimPtr(handle));
  }

  simGetValue(handle: SimHandle, name: string): number {
    return simlin_sim_get_value(this.getSimPtr(handle), name);
  }

  simSetValue(handle: SimHandle, name: string, value: number): void {
    simlin_sim_set_value(this.getSimPtr(handle), name, value);
  }

  simGetSeries(handle: SimHandle, name: string): Float64Array {
    return simlin_sim_get_series(this.getSimPtr(handle), name, this.simGetStepCount(handle));
  }

  simGetVarNames(handle: SimHandle): string[] {
    return simlin_sim_get_var_names_fn(this.getSimPtr(handle));
  }

  simGetResults(handle: SimHandle): SimResults {
    const varNames = this.simGetVarNames(handle);
    const stepCount = this.simGetStepCount(handle);
    const values = new Float64Array(varNames.length * stepCount);
    varNames.forEach((name, i) => values.set(this.simGetSeries(handle, name), i * stepCount));
    return { varNames, stepCount, values };
  }

  simGetLinks(handle: SimHandle): Link[] {
    return convertLinks(simlin_analyze_get_links(this.getSimPtr(handle)));
  }

  simGetLoops(handle: SimHandle): LoopList {
    return convertLoops(simlin_analyze_get_loops_runtime(this.getSimPtr(handle)));
  }
}
