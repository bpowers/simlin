// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The kinds of file a project is imported from, as the extensions of their
 * names: Vensim's, and those that Stella and others give XMILE.
 */
export const MODEL_FILE_EXTENSIONS = ['mdl', 'stmx', 'itmx', 'xmile'] as const;
export type ModelFileExtension = (typeof MODEL_FILE_EXTENSIONS)[number];

export function isModelFileExtension(value: unknown): value is ModelFileExtension {
  return (MODEL_FILE_EXTENSIONS as readonly unknown[]).includes(value);
}

/** Which of them a file is, by its name. One of no such name is read as XMILE. */
export function modelFileExtension(fileName: string): ModelFileExtension {
  const extension = /\.([^.]+)$/.exec(fileName)?.[1].toLowerCase();
  return isModelFileExtension(extension) ? extension : 'xmile';
}

/** A file that a project is imported from, where its text is all of it. */
export interface ModelFile {
  readonly text: string;
  readonly extension: ModelFileExtension;
}
