// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Every diagram element finds the variable it draws, over every model under
// test/ as the REAL engine reads and serializes it. The Editor finds an
// element's results, errors and edits through its name, so an element that names
// no variable is drawn and cannot be used. The names of the variables themselves
// are held to the engine by src/engine/tests/canonicalize.test.ts.

import { describe, it, expect } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import type { JsonProject } from '@simlin/engine';

import { isNamedViewElement, projectFromJson } from '../datamodel';

// Skipped without a built engine, as in datamodel-roundtrip-e2e.test.ts.
const wasmPath = path.join(__dirname, '..', '..', 'engine', 'core', 'libsimlin.wasm');
const describeIfEngine = fs.existsSync(wasmPath) ? describe : describe.skip;

function modelFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return modelFiles(file);
    }
    return /\.(mdl|stmx|itmx|xmile|xml)$/i.test(entry.name) ? [file] : [];
  });
}

describeIfEngine('the names of diagram elements', () => {
  it('name a variable, in every model under test/', async () => {
    const engine = await import('@simlin/engine');
    await engine.resetWasm();
    engine.configureWasm({ source: fs.readFileSync(wasmPath) });
    await engine.ready();

    let elements = 0;
    const orphans = new Set<string>();
    for (const file of modelFiles(path.join(__dirname, '..', '..', '..', 'test'))) {
      const data = fs.readFileSync(file);
      let project: InstanceType<typeof engine.Project>;
      try {
        project = /\.mdl$/i.test(file) ? await engine.Project.openVensim(data) : await engine.Project.open(data);
      } catch {
        continue; // a file our reader refuses has no diagram
      }
      for (const model of projectFromJson(JSON.parse(await project.serializeJson()) as JsonProject).models.values()) {
        for (const el of model.views.flatMap((view) => view.elements.filter(isNamedViewElement))) {
          elements++;
          if (!model.variables.has(el.ident)) {
            orphans.add(`${path.basename(file)}: ${el.name}`);
          }
        }
      }
      await project.dispose();
    }
    expect(elements).toBeGreaterThan(1000);
    // These files draw a lookup function they declare outside their variables.
    expect([...orphans].sort()).toEqual(
      ['test_lookups', 'test_lookups_xpts_sep', 'test_lookups_xscale', 'test_lookups_ypts_sep'].map(
        (name) => `${name}.xmile: lookup_function_table`,
      ),
    );
  }, 60_000);
});
