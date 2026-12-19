// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * canonicalizeIdent against the engine whose rule it copies. Every expected
 * value is the engine's own answer: the names it lists for a model's variables
 * (`getVarNames`, which answers canonical names). The names are every variable
 * and module of every model under test/, and a list of spellings no model there
 * has, one for each step of the rule.
 */

import { describe, it, expect, beforeAll } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { Project, configureWasm, ready, resetWasm } from '../src';
import type { JsonProject } from '../src';
import { canonicalizeIdent } from '../src/internal/canonicalize';

const MODELS = path.join(__dirname, '..', '..', '..', 'test');

const SPELLINGS: ReadonlyArray<string> = [
  // case, whitespace, trimming
  'Hello World',
  'Population',
  'room_temperature',
  '   a b\t',
  'a \n\r\t b',
  'a\u{00A0}b',
  'a__b',
  'a _ b',
  // The ends: whitespace as Unicode has it, which is not what String.trim strips.
  '\u{2003}a\u{0085}',
  'a\u{FEFF}',
  // line breaks and backslashes as files spell them
  'a\\nb',
  'a \\r\\n b',
  'a\\\\b',
  'a\\qb',
  'a\\',
  // periods and quotes
  'a.b',
  '"a.b"',
  '"Goal 1.5 for Temperature"',
  'Goal 1.5 for Temperature',
  '"goal_1\u{2024}5_for_temperature"',
  'a."b c"',
  '"a/d"."b c"',
  '"a/d".b',
  '"quoted"',
  '" b c "',
  '"a/d"."b \\"c\\""',
  'a "b.c',
  '"',
  // outside ASCII, and lowercasing that is not one letter for one
  'Å\nB',
  'ΟΔΟΣ ΟΔΟΣ',
  'İstanbul',
  'stdlib\u{205A}smth1',
  'model\u{00B7}variable',
];

function modelFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return modelFiles(file);
    }
    return /\.(mdl|stmx|itmx|xmile|xml)$/i.test(entry.name) ? [file] : [];
  });
}

/** The name the engine knows a variable called `name` by. */
async function engineName(name: string): Promise<string> {
  const project = await Project.openJson(
    JSON.stringify({
      name: 'one',
      simSpecs: { startTime: 0, endTime: 1, dt: '1' },
      models: [{ name: 'main', auxiliaries: [{ name, equation: '1' }] }],
    }),
  );
  try {
    const names = await (await project.mainModel()).getVarNames();
    expect(names).toHaveLength(1);
    return names[0];
  } finally {
    await project.dispose();
  }
}

describe('canonicalizeIdent answers as the engine does', () => {
  beforeAll(async () => {
    await resetWasm();
    configureWasm({ source: fs.readFileSync(path.join(__dirname, '..', 'core', 'libsimlin.wasm')) });
    await ready();
  });

  it('for every variable of every model under test/', async () => {
    let models = 0;
    let withPeriod = 0;
    const wrong: string[] = [];
    for (const file of modelFiles(MODELS)) {
      const data = fs.readFileSync(file);
      let project: Project;
      try {
        project = /\.mdl$/i.test(file) ? await Project.openVensim(data) : await Project.open(data);
      } catch {
        continue; // a file our reader refuses names nothing
      }
      const json = JSON.parse(await project.serializeJson()) as JsonProject;
      for (const model of json.models) {
        models++;
        const known = new Set(await (await project.getModel(model.name)).getVarNames());
        const variables = [model.stocks, model.flows, model.auxiliaries, model.modules];
        const names = variables.flatMap((list) => (list ?? []).map((v: { name: string }) => v.name));
        withPeriod += names.filter((name) => name.includes('.')).length;
        wrong.push(...names.filter((name) => !known.has(canonicalizeIdent(name))));
        expect(known.size, `${file}: ${model.name}`).toBe(names.length);
      }
      await project.dispose();
    }
    expect(wrong).toEqual([]);
    // The walk found the models, and at least C-LEARN's name with a period.
    expect(models).toBeGreaterThan(450);
    expect(withPeriod).toBeGreaterThan(0);
  }, 60_000);

  for (const name of SPELLINGS) {
    it(`for ${JSON.stringify(name)}`, async () => {
      const known = await engineName(name);
      expect(canonicalizeIdent(name)).toBe(known);
      // Names are canonicalized again on their way through lookups.
      expect(canonicalizeIdent(known)).toBe(await engineName(known));
    });
  }
});
