// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core

import type { ModelFileExtension } from '@simlin/core/model-file';
import { SimlinSaveFormat } from '@simlin/engine';

/** The file that a project was imported from, where a host keeps it. */
export interface ImportedFile {
  readonly extension: ModelFileExtension;
  /**
   * What is in it, byte for byte. Rejects, with a message for the person, when
   * it cannot be had.
   */
  readonly read: () => Promise<Uint8Array>;
}

/** The kinds of file that a project can be saved into, and the format of each. */
const FORMATS: Readonly<Partial<Record<ModelFileExtension, SimlinSaveFormat>>> = {
  stmx: SimlinSaveFormat.Xmile,
  itmx: SimlinSaveFormat.Xmile,
  xmile: SimlinSaveFormat.Xmile,
};

/** The format of a file, if a project can be saved into it. */
export function formatToSaveInto(file: ImportedFile | undefined): SimlinSaveFormat | undefined {
  return file && FORMATS[file.extension];
}
