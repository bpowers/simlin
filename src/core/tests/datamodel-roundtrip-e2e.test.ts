// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// End-to-end regression for silent variable data-loss through the REAL engine.
//
// A pure fromJson<->toJson test (datamodel.test.ts) can pass while still using
// a wrong JSON key name, because both halves agree on the typo. These tests
// instead drive the actual Rust serializer (src/simlin-formats/src/json.rs) via
// the WASM engine, so a key name that does not match the serializer is caught:
// the engine drops the unknown field and the survival assertion fails.
//
// The scenario mirrors the editor's persistence path exactly. The editor loads
// a serialized project, builds the in-memory datamodel, and -- on any edit --
// re-serializes a variable as a FULL upsert (replace-by-UID, see
// src/simlin-edit/src/patch.rs). Any wire field datamodel.ts fails to
// round-trip is therefore dropped the moment the user edits an unrelated field.

import { describe, it, expect, beforeAll } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import type { JsonProjectPatch } from '@simlin/engine';

import { projectFromJson, projectToJson, auxToJson, flowToJson, stockToJson, moduleToJson } from '../datamodel';

// This e2e drives the REAL WASM engine, so it needs `pnpm build` to have
// produced the engine package (lib/) and libsimlin.wasm. Keep `pnpm --filter
// @simlin/core test` runnable standalone on a clean checkout by SKIPPING (not
// failing) when the built engine is absent; CI and the pre-commit hook build
// first, so this integration coverage always runs there. The @simlin/engine
// VALUE import is dynamic (inside loadWasm) so a missing build does not break
// module resolution for the skipped suite -- the pure datamodel.test.ts still
// covers every field without the engine.
const wasmPath = path.join(__dirname, '..', '..', 'engine', 'core', 'libsimlin.wasm');
const engineBuilt = fs.existsSync(wasmPath);
const describeIfEngine = engineBuilt ? describe : describe.skip;
if (!engineBuilt) {
  console.warn(
    `[datamodel-roundtrip-e2e] skipping engine-backed checks: ${wasmPath} not found; run \`pnpm build\` to exercise them.`,
  );
}

type EngineModule = typeof import('@simlin/engine');
let engine: EngineModule;

async function loadWasm(): Promise<void> {
  engine = await import('@simlin/engine');
  const wasmBuffer = fs.readFileSync(wasmPath);
  await engine.resetWasm();
  engine.configureWasm({ source: wasmBuffer });
  await engine.ready();
}

// A project whose variables carry every field that datamodel.ts previously
// dropped. Key names are camelCase to match the Rust serializer.
const BASE_PROJECT = JSON.stringify({
  name: 'roundtrip',
  simSpecs: { startTime: 0, endTime: 10, dt: '1' },
  dimensions: [{ name: 'region', elements: ['north', 'south'] }],
  models: [
    {
      name: 'main',
      stocks: [
        {
          name: 'level',
          inflows: [],
          outflows: [],
          initialEquation: '0',
          // [1] ACTIVE INITIAL on a stock.
          compat: { activeInitial: '5' },
        },
        {
          name: 'belt',
          inflows: ['loading'],
          outflows: ['shipping', 'leak'],
          initialEquation: '0',
          // [6] conveyor stock: every belt option set, to catch key-name typos.
          compat: {
            conveyor: {
              transitTime: '5',
              capacity: '100',
              inflowLimit: '10',
              sample: '1',
              arrest: '2',
              discrete: true,
              batchIntegrity: true,
              oneAtATime: true,
              exponentialLeak: true,
              ignoreEarlierZoneLosses: true,
              otherOptions: ['fifo=true'],
            },
          },
        },
        {
          name: 'backlog',
          inflows: [],
          outflows: ['serve', 'spill'],
          initialEquation: '0',
          // [7] queue stock: the marker is a bare empty object.
          compat: { queue: {} },
        },
        {
          // [11] display-spelling stock name (issue #906): the engine stores
          // names verbatim, so a TS-side canonicalization to `reservoir_level`
          // would surface as a changed name below.
          name: 'Reservoir Level',
          inflows: [],
          outflows: [],
          initialEquation: '0',
        },
      ],
      flows: [
        {
          name: 'loading',
          equation: '1',
          // [8] spreadflow inflow placement (dist carries a payload).
          compat: { spreadflow: { type: 'dist', distribution: '1 + 2' } },
        },
        // The conveyor's primary outflow is pass-driven: no equation.
        { name: 'shipping' },
        {
          name: 'leak',
          // [9] conveyor leakage outflow with every option set.
          compat: { leakage: { fraction: '0.1', integers: true, zoneStart: '0', zoneEnd: '1' } },
        },
        { name: 'serve', equation: '1' },
        {
          name: 'spill',
          // [10] queue overflow outflow.
          compat: { overflow: true },
        },
        // [11] display-spelling flow name (issue #906).
        { name: 'Fill Rate', equation: '1' },
      ],
      auxiliaries: [
        {
          name: 'imported',
          equation: '0',
          // [5] external-data reference (GET DIRECT DATA).
          compat: {
            dataSource: {
              kind: 'data',
              file: 'data.xlsx',
              tabOrDelimiter: 'Sheet1',
              rowOrCol: 'A',
              cell: 'B2',
            },
          },
        },
        {
          name: 'arrayed',
          arrayedEquation: {
            dimensions: ['region'],
            // [3] EXCEPT default equation + flag.
            equation: '99',
            hasExceptDefault: true,
            elements: [
              {
                subscript: 'north',
                equation: '1',
                // [4] per-element graphical function + per-element ACTIVE INITIAL.
                graphicalFunction: { yPoints: [0, 1, 2], xScale: { min: 0, max: 2 }, yScale: { min: 0, max: 2 } },
                compat: { activeInitial: '3' },
              },
            ],
          },
        },
        // [11] display-spelling aux names (issue #906), including the encoded
        // line-break form imported Stella models carry.
        { name: 'Total Students', equation: '2' },
        { name: 'testing\\nassymptomatic', equation: '3' },
      ],
      modules: [
        {
          name: 'sub_inst',
          modelName: 'sub',
          // Module compat: the engine reads canBeModuleInput, isPublic, dataSource.
          compat: {
            canBeModuleInput: true,
            isPublic: true,
            dataSource: {
              kind: 'constants',
              file: 'c.csv',
              tabOrDelimiter: ',',
              rowOrCol: '1',
              cell: 'A1',
            },
          },
        },
        // [11] display-spelling module name (issue #906).
        { name: 'Sub Copy', modelName: 'sub' },
      ],
    },
    {
      name: 'sub',
      stocks: [],
      flows: [],
      auxiliaries: [{ name: 'out', equation: '1' }],
    },
  ],
});

interface ParsedAux {
  name: string;
  compat?: { activeInitial?: string; dataSource?: Record<string, string> };
  arrayedEquation?: {
    equation?: string;
    hasExceptDefault?: boolean;
    elements?: {
      subscript: string;
      equation: string;
      compat?: { activeInitial?: string };
      graphicalFunction?: { yPoints?: number[] };
    }[];
  };
}
interface ParsedStock {
  name: string;
  compat?: {
    activeInitial?: string;
    conveyor?: Record<string, unknown>;
    queue?: Record<string, unknown>;
  };
}
interface ParsedFlow {
  name: string;
  compat?: {
    leakage?: Record<string, unknown>;
    spreadflow?: Record<string, unknown>;
    overflow?: boolean;
  };
}
interface ParsedModule {
  name: string;
  compat?: { canBeModuleInput?: boolean; isPublic?: boolean; dataSource?: Record<string, string> };
}
interface ParsedModel {
  name: string;
  stocks: ParsedStock[];
  flows: ParsedFlow[];
  auxiliaries: ParsedAux[];
  modules?: ParsedModule[];
}
interface ParsedProject {
  models: ParsedModel[];
}

async function serializeProject(json: string): Promise<ParsedProject> {
  const project = await engine.Project.openJson(json);
  try {
    return JSON.parse(await project.serializeJson()) as ParsedProject;
  } finally {
    await project.dispose();
  }
}

function findAux(parsed: ParsedProject, name: string): ParsedAux {
  const aux = parsed.models[0].auxiliaries.find((a) => a.name === name);
  if (!aux) {
    throw new Error(`aux ${name} not found`);
  }
  return aux;
}

function findFlow(parsed: ParsedProject, name: string): ParsedFlow {
  const flow = parsed.models[0].flows.find((f) => f.name === name);
  if (!flow) {
    throw new Error(`flow ${name} not found`);
  }
  return flow;
}

function assertAllFieldsPresent(parsed: ParsedProject): void {
  const stock = parsed.models[0].stocks.find((s) => s.name === 'level');
  expect(stock?.compat?.activeInitial).toBe('5');

  const belt = parsed.models[0].stocks.find((s) => s.name === 'belt');
  expect(belt?.compat?.conveyor).toEqual({
    transitTime: '5',
    capacity: '100',
    inflowLimit: '10',
    sample: '1',
    arrest: '2',
    discrete: true,
    batchIntegrity: true,
    oneAtATime: true,
    exponentialLeak: true,
    ignoreEarlierZoneLosses: true,
    otherOptions: ['fifo=true'],
  });

  const backlog = parsed.models[0].stocks.find((s) => s.name === 'backlog');
  expect(backlog?.compat?.queue).toEqual({});

  expect(findFlow(parsed, 'loading').compat?.spreadflow).toEqual({ type: 'dist', distribution: '1 + 2' });
  expect(findFlow(parsed, 'leak').compat?.leakage).toEqual({
    fraction: '0.1',
    integers: true,
    zoneStart: '0',
    zoneEnd: '1',
  });
  expect(findFlow(parsed, 'spill').compat?.overflow).toBe(true);

  const imported = findAux(parsed, 'imported');
  expect(imported.compat?.dataSource).toEqual({
    kind: 'data',
    file: 'data.xlsx',
    tabOrDelimiter: 'Sheet1',
    rowOrCol: 'A',
    cell: 'B2',
  });

  const arrayed = findAux(parsed, 'arrayed');
  expect(arrayed.arrayedEquation?.equation).toBe('99');
  expect(arrayed.arrayedEquation?.hasExceptDefault).toBe(true);
  const north = arrayed.arrayedEquation?.elements?.find((e) => e.subscript === 'north');
  expect(north?.graphicalFunction?.yPoints).toEqual([0, 1, 2]);
  expect(north?.compat?.activeInitial).toBe('3');

  // [11] Display spellings survive verbatim (issues #890/#906): the engine
  // stores the payload's `name` as-is and matches canonically, so a TS-side
  // canonicalization anywhere on the load -> upsert path shows up here as a
  // downgraded name (e.g. `total_students`).
  expect(parsed.models[0].stocks.some((s) => s.name === 'Reservoir Level')).toBe(true);
  expect(parsed.models[0].flows.some((f) => f.name === 'Fill Rate')).toBe(true);
  expect(parsed.models[0].auxiliaries.some((a) => a.name === 'Total Students')).toBe(true);
  expect(parsed.models[0].auxiliaries.some((a) => a.name === 'testing\\nassymptomatic')).toBe(true);
  expect(parsed.models[0].modules?.some((m) => m.name === 'Sub Copy')).toBe(true);

  const module = parsed.models[0].modules?.find((m) => m.name === 'sub_inst');
  expect(module?.compat?.canBeModuleInput).toBe(true);
  expect(module?.compat?.isPublic).toBe(true);
  expect(module?.compat?.dataSource).toEqual({
    kind: 'constants',
    file: 'c.csv',
    tabOrDelimiter: ',',
    rowOrCol: '1',
    cell: 'A1',
  });
}

describeIfEngine('datamodel round-trip through the real engine serializer', () => {
  beforeAll(async () => {
    await loadWasm();
  });

  it('the engine preserves the fields the editor must round-trip (validates key names)', async () => {
    // Sanity: the serializer keeps every field when the JSON uses these keys.
    assertAllFieldsPresent(await serializeProject(BASE_PROJECT));
  });

  it('survives a datamodel fromJson -> toJson cycle re-fed to the engine', async () => {
    const engineJson = await serializeProject(BASE_PROJECT);

    // The exact editor in-memory transform: engine JSON -> datamodel -> JSON.
    const datamodel = projectFromJson(engineJson as never);
    const rebuiltJson = JSON.stringify(projectToJson(datamodel));

    // Re-open the datamodel-produced JSON in the engine and re-serialize: a key
    // datamodel.ts got wrong on read OR write would be gone by now.
    assertAllFieldsPresent(await serializeProject(rebuiltJson));
  });

  it('survives a full upsert replace (the literal data-loss bug)', async () => {
    const project = await engine.Project.openJson(BASE_PROJECT);
    try {
      const datamodel = projectFromJson(JSON.parse(await project.serializeJson()) as never);
      const model = datamodel.models.get('main');
      if (!model) {
        throw new Error('main model missing');
      }

      const level = model.variables.get('level');
      const belt = model.variables.get('belt');
      const backlog = model.variables.get('backlog');
      const loading = model.variables.get('loading');
      const leak = model.variables.get('leak');
      const spill = model.variables.get('spill');
      const imported = model.variables.get('imported');
      const arrayed = model.variables.get('arrayed');
      const subInst = model.variables.get('sub_inst');
      // Display-named variables live under their CANONICAL Map keys.
      const reservoir = model.variables.get('reservoir_level');
      const fillRate = model.variables.get('fill_rate');
      const totalStudents = model.variables.get('total_students');
      const testingAssym = model.variables.get('testing_assymptomatic');
      const subCopy = model.variables.get('sub_copy');
      if (
        level?.type !== 'stock' ||
        belt?.type !== 'stock' ||
        backlog?.type !== 'stock' ||
        loading?.type !== 'flow' ||
        leak?.type !== 'flow' ||
        spill?.type !== 'flow' ||
        imported?.type !== 'aux' ||
        arrayed?.type !== 'aux' ||
        subInst?.type !== 'module' ||
        reservoir?.type !== 'stock' ||
        fillRate?.type !== 'flow' ||
        totalStudents?.type !== 'aux' ||
        testingAssym?.type !== 'aux' ||
        subCopy?.type !== 'module'
      ) {
        throw new Error('expected variables missing');
      }

      // Rebuild each variable as a full upsert -- exactly what the editor sends
      // when the user edits any single field. allowErrors so model-validity
      // diagnostics never mask the survival assertion.
      const patch: JsonProjectPatch = {
        models: [
          {
            name: 'main',
            ops: [
              { type: 'upsertStock', payload: { stock: stockToJson(level) } },
              { type: 'upsertStock', payload: { stock: stockToJson(belt) } },
              { type: 'upsertStock', payload: { stock: stockToJson(backlog) } },
              { type: 'upsertFlow', payload: { flow: flowToJson(loading) } },
              { type: 'upsertFlow', payload: { flow: flowToJson(leak) } },
              { type: 'upsertFlow', payload: { flow: flowToJson(spill) } },
              { type: 'upsertAux', payload: { aux: auxToJson(imported) } },
              { type: 'upsertAux', payload: { aux: auxToJson(arrayed) } },
              { type: 'upsertModule', payload: { module: moduleToJson(subInst) } },
              // The issue #906 erosion: before rawName, these upserts sent the
              // canonical ident as `name`, downgrading the display spelling.
              { type: 'upsertStock', payload: { stock: stockToJson(reservoir) } },
              { type: 'upsertFlow', payload: { flow: flowToJson(fillRate) } },
              { type: 'upsertAux', payload: { aux: auxToJson(totalStudents) } },
              { type: 'upsertAux', payload: { aux: auxToJson(testingAssym) } },
              { type: 'upsertModule', payload: { module: moduleToJson(subCopy) } },
            ],
          },
        ],
      };
      await project.applyPatch(patch, { allowErrors: true });

      assertAllFieldsPresent(JSON.parse(await project.serializeJson()) as ParsedProject);
    } finally {
      await project.dispose();
    }
  });
});
