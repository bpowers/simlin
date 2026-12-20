// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Import and export functions

import { getExports } from '@simlin/engine/internal/wasm';
import {
  free,
  copyToWasm,
  copyFromWasm,
  allocOutPtr,
  readOutPtr,
  allocOutUsize,
  readOutUsize,
  stringToWasm,
} from './memory';
import { ErrorDetail, SimlinProjectPtr, SimlinSaveFormat } from './types';
import {
  simlin_error_free,
  simlin_error_get_code,
  simlin_error_get_message,
  readAllErrorDetails,
  SimlinError,
} from './error';

/**
 * Open a project from XMILE format.
 * @param data XMILE XML data
 * @returns Project pointer
 */
export function simlin_project_open_xmile(data: Uint8Array): SimlinProjectPtr {
  const exports = getExports();
  const fn = exports.simlin_project_open_xmile as (ptr: number, len: number, outErr: number) => number;

  const dataPtr = copyToWasm(data);
  const outErrPtr = allocOutPtr();

  try {
    const result = fn(dataPtr, data.length, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    return result;
  } finally {
    free(dataPtr);
    free(outErrPtr);
  }
}

/**
 * Open a project from Vensim MDL format.
 * @param data MDL file data
 * @returns Project pointer
 */
export function simlin_project_open_vensim(data: Uint8Array): SimlinProjectPtr {
  const exports = getExports();
  const importFn = exports.simlin_project_open_vensim as (ptr: number, len: number, outErr: number) => number;
  const dataPtr = copyToWasm(data);
  const outErrPtr = allocOutPtr();

  try {
    const result = importFn(dataPtr, data.length, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    return result;
  } finally {
    free(dataPtr);
    free(outErrPtr);
  }
}

/**
 * Serialize a project to XMILE format.
 * @param project Project pointer
 * @returns XMILE XML data
 */
export function simlin_project_serialize_xmile(project: SimlinProjectPtr): Uint8Array {
  const exports = getExports();
  const fn = exports.simlin_project_serialize_xmile as (
    proj: number,
    outBuf: number,
    outLen: number,
    outErr: number,
  ) => void;

  const outBufPtr = allocOutPtr();
  const outLenPtr = allocOutUsize();
  const outErrPtr = allocOutPtr();

  try {
    fn(project, outBufPtr, outLenPtr, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    const bufPtr = readOutPtr(outBufPtr);
    const len = readOutUsize(outLenPtr);
    const data = copyFromWasm(bufPtr, len);
    free(bufPtr);
    return data;
  } finally {
    free(outBufPtr);
    free(outLenPtr);
    free(outErrPtr);
  }
}

/**
 * Save a project into the file it was opened from.
 * @param project Project pointer
 * @param format The file's format
 * @param original The bytes the file holds
 * @returns The bytes to put there, and what is to be said of them
 */
export function simlin_project_save_into(
  project: SimlinProjectPtr,
  format: SimlinSaveFormat,
  original: Uint8Array,
): { data: Uint8Array; said: ErrorDetail[] } {
  const exports = getExports();
  const fn = exports.simlin_project_save_into as (
    proj: number,
    format: number,
    original: number,
    originalLen: number,
    outBuf: number,
    outLen: number,
    outCollected: number,
    outErr: number,
  ) => void;

  const originalPtr = copyToWasm(original);
  const outBufPtr = allocOutPtr();
  const outLenPtr = allocOutUsize();
  const outCollectedPtr = allocOutPtr();
  const outErrPtr = allocOutPtr();

  try {
    fn(project, format, originalPtr, original.length, outBufPtr, outLenPtr, outCollectedPtr, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    const bufPtr = readOutPtr(outBufPtr);
    const data = copyFromWasm(bufPtr, readOutUsize(outLenPtr));
    free(bufPtr);
    const collectedPtr = readOutPtr(outCollectedPtr);
    const said = readAllErrorDetails(collectedPtr);
    simlin_error_free(collectedPtr);
    return { data, said };
  } finally {
    free(originalPtr);
    free(outBufPtr);
    free(outLenPtr);
    free(outCollectedPtr);
    free(outErrPtr);
  }
}

/**
 * Render a project model's diagram as SVG.
 * @param project Project pointer
 * @param modelName Model name
 * @returns SVG data as UTF-8 bytes
 */
export function simlin_project_render_svg(project: SimlinProjectPtr, modelName: string): Uint8Array {
  return renderModel('simlin_project_render_svg', project, modelName);
}

/**
 * Render a project model's diagram as a display list.
 * @param project Project pointer
 * @param modelName Model name
 * @returns The scene as UTF-8 JSON (`Scene` of ../scene)
 */
export function simlin_project_render_scene(project: SimlinProjectPtr, modelName: string): Uint8Array {
  return renderModel('simlin_project_render_scene', project, modelName);
}

function renderModel(
  render: 'simlin_project_render_svg' | 'simlin_project_render_scene',
  project: SimlinProjectPtr,
  modelName: string,
): Uint8Array {
  const exports = getExports();
  const renderFn = exports[render] as (
    proj: number,
    name: number,
    outBuf: number,
    outLen: number,
    outErr: number,
  ) => void;

  const namePtr = stringToWasm(modelName);
  const outBufPtr = allocOutPtr();
  const outLenPtr = allocOutUsize();
  const outErrPtr = allocOutPtr();

  try {
    renderFn(project, namePtr, outBufPtr, outLenPtr, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    const bufPtr = readOutPtr(outBufPtr);
    const len = readOutUsize(outLenPtr);
    const data = copyFromWasm(bufPtr, len);
    free(bufPtr);
    return data;
  } finally {
    free(namePtr);
    free(outBufPtr);
    free(outLenPtr);
    free(outErrPtr);
  }
}

/**
 * Render a project model's diagram as a PNG image.
 * @param project Project pointer
 * @param modelName Model name
 * @param width Target width in pixels (0 for intrinsic)
 * @param height Target height in pixels (0 for intrinsic)
 * @returns PNG image data
 */
export function simlin_project_render_png(
  project: SimlinProjectPtr,
  modelName: string,
  width: number,
  height: number,
): Uint8Array {
  const exports = getExports();
  const renderFn = exports.simlin_project_render_png as
    | ((
        proj: number,
        name: number,
        width: number,
        height: number,
        outBuf: number,
        outLen: number,
        outErr: number,
      ) => void)
    | undefined;
  // The browser wasm artifact is built without png_render (the rasterization
  // stack is ~17% of the binary); only the full artifact Node loads has it.
  if (typeof renderFn !== 'function') {
    throw new Error('PNG rendering is not available in this build of libsimlin (browser builds omit png_render)');
  }

  const namePtr = stringToWasm(modelName);
  const outBufPtr = allocOutPtr();
  const outLenPtr = allocOutUsize();
  const outErrPtr = allocOutPtr();

  try {
    renderFn(project, namePtr, width, height, outBufPtr, outLenPtr, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    const bufPtr = readOutPtr(outBufPtr);
    const len = readOutUsize(outLenPtr);
    const data = copyFromWasm(bufPtr, len);
    free(bufPtr);
    return data;
  } finally {
    free(namePtr);
    free(outBufPtr);
    free(outLenPtr);
    free(outErrPtr);
  }
}
