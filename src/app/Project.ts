// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

export interface Project {
  id: string;
  displayName: string;
  description: string;
  tags: string[];
  file: string;
  /** The kind of file it was imported from, where the server keeps that. */
  originalExtension?: string;
}
