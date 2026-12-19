// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

import { uint8ArraysEqual } from '@simlin/core/common';

import type { ProtobufProjectData } from './Editor';
import { loadProject, saveProject, type ProjectEndpoint, type SaveResult } from './hosted-web-editor-core';

type Bytes = Readonly<Uint8Array>;

/** What is known of a project's copy on the server. */
export interface ServerCopy {
  /** What it had when it was opened, or was last known to take. */
  readonly stored: Bytes;
  /** The last one sent that it did not say it took. It may have. */
  readonly unanswered?: Bytes;
  /** Whether to look at what it has before the next save. */
  readonly inDoubt: boolean;
}

type Look =
  | { readonly kind: 'has it' | 'has ours'; readonly version: number }
  | { readonly kind: 'has another' }
  | Extract<SaveResult, { kind: 'error' }>;

/**
 * Saves one project, and says of each save what is true of it.
 *
 * The server knows a version by its number alone. That says nothing when the
 * answer to a save was lost, since the save may have been made, nor when the
 * project was deleted and made again under its name, since its numbers start
 * again. So whenever a save does not go well, and before the first one of work
 * that was kept, what the server has is compared with what this page sent and
 * last knew it to have; only over one of those is anything saved.
 */
export class ProjectSaver {
  private readonly endpoint: ProjectEndpoint;
  private known: ServerCopy;

  constructor(endpoint: ProjectEndpoint, known: ServerCopy) {
    this.endpoint = endpoint;
    this.known = known;
  }

  get serverCopy(): ServerCopy {
    return this.known;
  }

  async save(project: ProtobufProjectData, version: number): Promise<SaveResult> {
    if (this.known.inDoubt) {
      const look = await this.look(project.data);
      if (look.kind === 'has it') {
        return this.saved(project.data, look.version);
      }
      if (look.kind !== 'has ours') {
        return look.kind === 'error' ? look : CONFLICT;
      }
      version = look.version;
    }
    let result = await saveProject(this.endpoint, project, version);
    if (result.kind === 'error' && result.reason === 'conflict') {
      const look = await this.look(project.data);
      if (look.kind === 'has ours' && look.version !== version) {
        // The one before, whose answer was lost: this goes over it.
        result = await saveProject(this.endpoint, project, look.version);
      } else if (look.kind === 'has it') {
        return this.saved(project.data, look.version);
      } else if (look.kind === 'error') {
        return look;
      }
    }
    if (result.kind === 'error' && (result.reason === 'lost' || result.reason === 'other')) {
      this.known = { ...this.known, unanswered: project.data };
      const look = await this.look(project.data);
      if (look.kind === 'has it') {
        return this.saved(project.data, look.version);
      }
      if (look.kind === 'has ours') {
        return { ...result, reason: 'other' };
      }
      return look.kind === 'has another' ? CONFLICT : result;
    }
    return result.kind === 'saved' ? this.saved(project.data, result.version) : result;
  }

  private saved(stored: Bytes, version: number): SaveResult {
    this.known = { stored, inDoubt: false };
    return { kind: 'saved', version };
  }

  /** What the server has, beside what was to be saved. */
  private async look(wanted: Bytes): Promise<Look> {
    const found = await loadProject(this.endpoint);
    this.known = { ...this.known, inDoubt: found.kind === 'error' };
    if (found.kind === 'error') {
      return {
        kind: 'error',
        reason: found.reason === 'unauthorized' ? 'unauthorized' : 'lost',
        message: found.message,
      };
    }
    const has = (bytes: Bytes | undefined): boolean =>
      bytes !== undefined && uint8ArraysEqual(found.projectBinary as Uint8Array, bytes as Uint8Array);
    if (has(wanted)) {
      return { kind: 'has it', version: found.projectVersion };
    }
    if (has(this.known.stored) || has(this.known.unanswered)) {
      return { kind: 'has ours', version: found.projectVersion };
    }
    this.known = { ...this.known, inDoubt: true };
    return { kind: 'has another' };
  }
}

const CONFLICT: SaveResult = {
  kind: 'error',
  reason: 'conflict',
  message: 'the project was changed somewhere else',
};
