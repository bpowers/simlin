// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * WorkerBackend: forwards all engine operations to a Web Worker via postMessage.
 *
 * All operations return Promises that resolve when the Worker responds.
 * Operations are strictly serialized via a FIFO queue to match WASM's
 * single-threaded execution model.
 *
 * Most input buffers are structured-cloned to preserve caller data.
 * WASM source buffers are transferred (zero-copy) during init since
 * they are large and used only once. Output buffers from the worker
 * are transferred for zero-copy.
 */

import type { EngineBackend, ProjectHandle, ModelHandle, SimHandle, SimResults } from './backend';
import type { ErrorDetail, SimlinJsonFormat, SimlinSaveFormat } from './internal/types';
import type { Link, LoopList, SavedFile } from './types';
import type { JsonProjectPatch } from './json-types';
import type { WasmConfig, WasmSourceProvider } from '@simlin/engine/internal/wasm';
import type { WorkerRequest, WorkerResponse } from './worker-protocol';
import { deserializeError } from './worker-protocol';

type PostFn = (msg: WorkerRequest, transfer?: Transferable[]) => void;
type OnMessageFn = (callback: (msg: WorkerResponse) => void) => void;

interface PendingRequest<T = unknown> {
  resolve: (value: T) => void;
  reject: (error: Error) => void;
}

/**
 * A FIFO queue entry: a function that sends the request and returns
 * a promise for the result, with a reject hook for termination.
 */
interface QueueEntry {
  execute: () => void;
  reject: (error: Error) => void;
}

export class WorkerBackend implements EngineBackend {
  private _post: PostFn;
  private _nextRequestId = 1;
  private _pending = new Map<number, PendingRequest>();
  private _initialized = false;
  /** The load under way, which every caller during it waits for. */
  private _initializing: Promise<void> | undefined = undefined;
  private _terminated = false;
  private _storedWasmConfig: WasmConfig | null = null;

  // FIFO queue for strict serialization
  private _queue: QueueEntry[] = [];
  private _processing = false;

  constructor(post: PostFn, onMessage: OnMessageFn) {
    this._post = post;
    onMessage((msg: WorkerResponse) => this.handleResponse(msg));
  }

  private handleResponse(msg: WorkerResponse): void {
    const pending = this._pending.get(msg.requestId);
    if (!pending) {
      return;
    }
    this._pending.delete(msg.requestId);

    if (msg.type === 'success') {
      pending.resolve(msg.result);
    } else {
      pending.reject(deserializeError(msg.error));
    }
  }

  /**
   * Send a request and return a promise for the result.
   * The request is enqueued and executed in FIFO order.
   */
  private sendRequest<T>(buildMessage: (requestId: number) => WorkerRequest, transfer?: Transferable[]): Promise<T> {
    if (this._terminated) {
      return Promise.reject(new Error('WorkerBackend terminated'));
    }
    return new Promise<T>((resolve, reject) => {
      this._queue.push({
        execute: () => {
          const requestId = this._nextRequestId++;
          this._pending.set(requestId, {
            resolve: (value: unknown) => {
              resolve(value as T);
              this.processNext();
            },
            reject: (error: Error) => {
              reject(error);
              this.processNext();
            },
          });
          try {
            const msg = buildMessage(requestId);
            this._post(msg, transfer);
          } catch (err) {
            this._pending.delete(requestId);
            reject(err instanceof Error ? err : new Error(String(err)));
            this.processNext();
          }
        },
        reject,
      });

      // Start processing if not already
      if (!this._processing) {
        this.processNext();
      }
    });
  }

  private processNext(): void {
    const entry = this._queue.shift();
    if (!entry) {
      this._processing = false;
      return;
    }
    this._processing = true;
    entry.execute();
  }

  // ---- Lifecycle ----

  private async resolveWasmSource(
    source?: WasmSourceProvider,
  ): Promise<{ buffer?: ArrayBuffer; url?: string; module?: WebAssembly.Module } | undefined> {
    if (source === undefined) {
      return undefined;
    }
    if (typeof source === 'function') {
      const resolved = await source();
      return this.resolveWasmSource(resolved);
    }
    if (source instanceof WebAssembly.Module) {
      // A compiled module is structured-cloneable (the engine shares the
      // compiled code with the worker; only instantiation happens there), so
      // it rides in the message body rather than the transfer list.
      return { module: source };
    }
    if (source instanceof Uint8Array) {
      // Extract the underlying ArrayBuffer region. For WASM sources this
      // avoids an extra multi-MB copy -- the buffer will be transferred
      // to the worker via postMessage transfer list instead of being
      // structured-cloned.
      if (
        source.buffer instanceof ArrayBuffer &&
        source.byteOffset === 0 &&
        source.byteLength === source.buffer.byteLength
      ) {
        return { buffer: source.buffer };
      }
      return { buffer: source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength) as ArrayBuffer };
    }
    if (source instanceof ArrayBuffer) {
      return { buffer: source };
    }
    if (source instanceof URL) {
      return { url: source.toString() };
    }
    if (typeof source === 'string') {
      // path or URL
      return { url: source };
    }
    // Every WasmSource member is handled above; a new one must be routed
    // through the worker protocol explicitly, not fall through as a URL.
    const exhaustive: never = source;
    throw new Error(`unsupported wasm source: ${String(exhaustive)}`);
  }

  init(wasmSource?: WasmSourceProvider): Promise<void> {
    if (this._initialized) {
      return Promise.resolve();
    }
    this._initializing ??= this.load(wasmSource).finally(() => {
      this._initializing = undefined;
    });
    return this._initializing;
  }

  private async load(wasmSource: WasmSourceProvider | undefined): Promise<void> {
    // Send stored wasm config to worker if any
    if (this._storedWasmConfig) {
      const resolved = await this.resolveWasmSource(this._storedWasmConfig.source);
      if (resolved) {
        const transfer = resolved.buffer ? [resolved.buffer] : undefined;
        await this.sendRequest<void>(
          (requestId) => ({
            type: 'configureWasm',
            requestId,
            config: { source: resolved.buffer, url: resolved.url, module: resolved.module },
          }),
          transfer,
        );
      }
      this._storedWasmConfig = null;
    }

    const resolved = await this.resolveWasmSource(wasmSource);
    const transfer = resolved?.buffer ? [resolved.buffer] : undefined;
    await this.sendRequest<void>(
      (requestId) => ({
        type: 'init',
        requestId,
        wasmSource: resolved?.buffer,
        wasmUrl: resolved?.url,
        wasmModule: resolved?.module,
      }),
      transfer,
    );
    this._initialized = true;
  }

  isInitialized(): boolean {
    return this._initialized;
  }

  async reset(): Promise<void> {
    await this.sendRequest<void>((requestId) => ({
      type: 'reset',
      requestId,
    }));
    this._initialized = false;
  }

  /**
   * Handle an unrecoverable worker error (WASM trap, uncaught exception).
   * Rejects all pending and queued requests with the given error and marks
   * the backend as terminated so stale references (callers that captured
   * the backend before the factory nulled the singleton) immediately reject
   * instead of posting to a dead worker.
   */
  handleWorkerError(error: Error): void {
    this._terminated = true;
    this._initialized = false;
    this._initializing = undefined;
    this._processing = false;

    // Drain the queue before rejecting pending requests. pending.reject()
    // calls processNext() which would otherwise dequeue and execute entries
    // against the dead worker instead of rejecting them directly.
    const queuedEntries = this._queue;
    this._queue = [];

    for (const [, pending] of this._pending) {
      pending.reject(error);
    }
    this._pending.clear();

    for (const entry of queuedEntries) {
      entry.reject(error);
    }
  }

  /**
   * Terminate this backend, rejecting all pending and queued requests.
   * After termination, all new requests will be immediately rejected.
   * Call this before terminating the underlying Worker to prevent
   * promise leaks.
   */
  terminate(): void {
    this._terminated = true;
    this._initialized = false;
    this._initializing = undefined;
    this._processing = false;

    const error = new Error('WorkerBackend terminated');

    // Drain the queue before rejecting pending requests (same reason as
    // handleWorkerError -- pending.reject() calls processNext()).
    const queuedEntries = this._queue;
    this._queue = [];

    for (const [, pending] of this._pending) {
      pending.reject(error);
    }
    this._pending.clear();

    for (const entry of queuedEntries) {
      entry.reject(error);
    }
  }

  configureWasm(config: WasmConfig): void {
    if (this._initialized || this._initializing) {
      throw new Error('WASM already initialized');
    }
    // Store config locally; it will be sent to the worker during init().
    // We can't resolve async sources here (sync method), so we defer.
    this._storedWasmConfig = config;
  }

  // ---- Project open operations ----

  projectOpenXmile(data: Uint8Array): Promise<ProjectHandle> {
    return this.sendRequest<ProjectHandle>((requestId) => ({
      type: 'projectOpenXmile',
      requestId,
      data,
    }));
  }

  projectOpenProtobuf(data: Uint8Array): Promise<ProjectHandle> {
    return this.sendRequest<ProjectHandle>((requestId) => ({
      type: 'projectOpenProtobuf',
      requestId,
      data,
    }));
  }

  projectOpenJson(data: Uint8Array, format: SimlinJsonFormat): Promise<ProjectHandle> {
    return this.sendRequest<ProjectHandle>((requestId) => ({
      type: 'projectOpenJson',
      requestId,
      data,
      format,
    }));
  }

  projectOpenVensim(data: Uint8Array): Promise<ProjectHandle> {
    return this.sendRequest<ProjectHandle>((requestId) => ({
      type: 'projectOpenVensim',
      requestId,
      data,
    }));
  }

  // ---- Project operations ----

  projectDispose(handle: ProjectHandle): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'projectDispose',
      requestId,
      handle,
    }));
  }

  projectGetModelCount(handle: ProjectHandle): Promise<number> {
    return this.sendRequest<number>((requestId) => ({
      type: 'projectGetModelCount',
      requestId,
      handle,
    }));
  }

  projectGetModelNames(handle: ProjectHandle): Promise<string[]> {
    return this.sendRequest<string[]>((requestId) => ({
      type: 'projectGetModelNames',
      requestId,
      handle,
    }));
  }

  projectGetModel(handle: ProjectHandle, name: string | null): Promise<ModelHandle> {
    return this.sendRequest<ModelHandle>((requestId) => ({
      type: 'projectGetModel',
      requestId,
      handle,
      name,
    }));
  }

  projectIsSimulatable(handle: ProjectHandle, modelName: string | null): Promise<boolean> {
    return this.sendRequest<boolean>((requestId) => ({
      type: 'projectIsSimulatable',
      requestId,
      handle,
      modelName,
    }));
  }

  projectSerializeProtobuf(handle: ProjectHandle): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectSerializeProtobuf',
      requestId,
      handle,
    }));
  }

  projectSerializeJson(
    handle: ProjectHandle,
    format: SimlinJsonFormat,
    includeStdlib: boolean = false,
  ): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectSerializeJson',
      requestId,
      handle,
      format,
      includeStdlib,
    }));
  }

  projectSerializeXmile(handle: ProjectHandle): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectSerializeXmile',
      requestId,
      handle,
    }));
  }

  projectSaveInto(handle: ProjectHandle, format: SimlinSaveFormat, original: Uint8Array): Promise<SavedFile> {
    return this.sendRequest<SavedFile>((requestId) => ({
      type: 'projectSaveInto',
      requestId,
      handle,
      format,
      original,
    }));
  }

  projectRenderSvg(handle: ProjectHandle, modelName: string): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectRenderSvg',
      requestId,
      handle,
      modelName,
    }));
  }

  projectRenderScene(handle: ProjectHandle, modelName: string): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectRenderScene',
      requestId,
      handle,
      modelName,
    }));
  }

  projectRenderPng(handle: ProjectHandle, modelName: string, width: number, height: number): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'projectRenderPng',
      requestId,
      handle,
      modelName,
      width,
      height,
    }));
  }

  projectGetErrors(handle: ProjectHandle): Promise<ErrorDetail[]> {
    return this.sendRequest<ErrorDetail[]>((requestId) => ({
      type: 'projectGetErrors',
      requestId,
      handle,
    }));
  }

  projectApplyPatch(
    handle: ProjectHandle,
    patch: JsonProjectPatch,
    dryRun: boolean,
    allowErrors: boolean,
  ): Promise<ErrorDetail[]> {
    return this.sendRequest<ErrorDetail[]>((requestId) => ({
      type: 'projectApplyPatch',
      requestId,
      handle,
      patchJson: JSON.stringify(patch),
      dryRun,
      allowErrors,
    }));
  }

  // ---- Model operations ----

  modelGetName(handle: ModelHandle): Promise<string> {
    return this.sendRequest<string>((requestId) => ({
      type: 'modelGetName',
      requestId,
      handle,
    }));
  }

  modelDispose(handle: ModelHandle): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'modelDispose',
      requestId,
      handle,
    }));
  }

  modelGetIncomingLinks(handle: ModelHandle, varName: string): Promise<string[]> {
    return this.sendRequest<string[]>((requestId) => ({
      type: 'modelGetIncomingLinks',
      requestId,
      handle,
      varName,
    }));
  }

  modelGetIncomingLinksOf(handle: ModelHandle, varNames: readonly string[]): Promise<(string[] | null)[]> {
    return this.sendRequest<(string[] | null)[]>((requestId) => ({
      type: 'modelGetIncomingLinksOf',
      requestId,
      handle,
      varNames,
    }));
  }

  modelGetLinks(handle: ModelHandle): Promise<Link[]> {
    return this.sendRequest<Link[]>((requestId) => ({
      type: 'modelGetLinks',
      requestId,
      handle,
    }));
  }

  modelGetLoops(handle: ModelHandle): Promise<LoopList> {
    return this.sendRequest<LoopList>((requestId) => ({
      type: 'modelGetLoops',
      requestId,
      handle,
    }));
  }

  modelGetLatexEquation(handle: ModelHandle, ident: string): Promise<string | null> {
    return this.sendRequest<string | null>((requestId) => ({
      type: 'modelGetLatexEquation',
      requestId,
      handle,
      ident,
    }));
  }

  modelGetVarJson(handle: ModelHandle, varName: string): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'modelGetVarJson',
      requestId,
      handle,
      varName,
    }));
  }

  modelGetVarNames(handle: ModelHandle, typeMask: number = 0, filter: string | null = null): Promise<string[]> {
    return this.sendRequest<string[]>((requestId) => ({
      type: 'modelGetVarNames',
      requestId,
      handle,
      typeMask,
      filter,
    }));
  }

  modelGetSimSpecsJson(handle: ModelHandle): Promise<Uint8Array> {
    return this.sendRequest<Uint8Array>((requestId) => ({
      type: 'modelGetSimSpecsJson',
      requestId,
      handle,
    }));
  }

  // ---- Sim operations ----

  simNew(modelHandle: ModelHandle): Promise<SimHandle> {
    return this.sendRequest<SimHandle>((requestId) => ({
      type: 'simNew',
      requestId,
      modelHandle,
    }));
  }

  simDispose(handle: SimHandle): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'simDispose',
      requestId,
      handle,
    }));
  }

  simRunTo(handle: SimHandle, time: number): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'simRunTo',
      requestId,
      handle,
      time,
    }));
  }

  simRunToEnd(handle: SimHandle): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'simRunToEnd',
      requestId,
      handle,
    }));
  }

  simReset(handle: SimHandle): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'simReset',
      requestId,
      handle,
    }));
  }

  simGetTime(handle: SimHandle): Promise<number> {
    return this.sendRequest<number>((requestId) => ({
      type: 'simGetTime',
      requestId,
      handle,
    }));
  }

  simGetStepCount(handle: SimHandle): Promise<number> {
    return this.sendRequest<number>((requestId) => ({
      type: 'simGetStepCount',
      requestId,
      handle,
    }));
  }

  simGetValue(handle: SimHandle, name: string): Promise<number> {
    return this.sendRequest<number>((requestId) => ({
      type: 'simGetValue',
      requestId,
      handle,
      name,
    }));
  }

  simSetValue(handle: SimHandle, name: string, value: number): Promise<void> {
    return this.sendRequest<void>((requestId) => ({
      type: 'simSetValue',
      requestId,
      handle,
      name,
      value,
    }));
  }

  simGetSeries(handle: SimHandle, name: string): Promise<Float64Array> {
    return this.sendRequest<Float64Array>((requestId) => ({
      type: 'simGetSeries',
      requestId,
      handle,
      name,
    }));
  }

  simGetVarNames(handle: SimHandle): Promise<string[]> {
    return this.sendRequest<string[]>((requestId) => ({
      type: 'simGetVarNames',
      requestId,
      handle,
    }));
  }

  simGetResults(handle: SimHandle): Promise<SimResults> {
    return this.sendRequest<SimResults>((requestId) => ({
      type: 'simGetResults',
      requestId,
      handle,
    }));
  }

  simGetLinks(handle: SimHandle): Promise<Link[]> {
    return this.sendRequest<Link[]>((requestId) => ({
      type: 'simGetLinks',
      requestId,
      handle,
    }));
  }

  simGetLoops(handle: SimHandle): Promise<LoopList> {
    return this.sendRequest<LoopList>((requestId) => ({
      type: 'simGetLoops',
      requestId,
      handle,
    }));
  }
}
