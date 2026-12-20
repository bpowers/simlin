// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Runs of a model by the interpreter and by generated code, in one engine, held to each
 * other: every number of them has to be the same to the last bit. The interpreter is
 * what the engine's own tests hold to what models mean.
 */

import type { ModelHandle, ProjectHandle, SimHandle } from '../src/backend';
import { DirectBackend } from '../src/direct-backend';
import { generateWhen } from '../src/internal/generated';

/** How many numbers were compared. */
export interface Compared {
  runs: number;
  numbers: number;
}

const bits = new DataView(new ArrayBuffer(8));
/** The bits of a number. Which of the numbers that are none it is says nothing. */
function same(a: number, b: number): boolean {
  if (Number.isNaN(a) || Number.isNaN(b)) {
    return Number.isNaN(a) && Number.isNaN(b);
  }
  bits.setFloat64(0, a);
  const x = bits.getBigUint64(0);
  bits.setFloat64(0, b);
  return x === bits.getBigUint64(0);
}

/** Everything that something does with a simulation gave, or what it ended with. */
type Seen = (number | string)[];

/**
 * Runs the main model of a project both ways, and says of the first thing that differs
 * what it is. It runs to its end, and unless that is all: with a third of its numbers changed, each third in
 * turn; and on its way it stops, is read, is given other numbers and goes on, and is made
 * again after a reset. Null if the project does not run.
 */
export function bothWays(
  backend: DirectBackend,
  open: () => ProjectHandle | null,
  compared: Compared,
  toTheEnd = false,
): string | undefined | null {
  const project = open();
  if (project === null) {
    return null;
  }
  try {
    const model = backend.projectGetModel(project, null);
    if (!backend.projectIsSimulatable(project, null)) {
      return null;
    }
    const names: string[] = [];
    const watch = (what: (sim: SimHandle, seen: Seen) => void): Seen[] =>
      (['never', 'always'] as const).map((how) => runOne(backend, model, how, what));
    const all = (sim: SimHandle, seen: Seen) => {
      backend.simRunToEnd(sim);
      const { varNames, stepCount, values } = backend.simGetResults(sim);
      names.splice(0, names.length, ...varNames);
      seen.push(stepCount);
      for (const value of values) {
        seen.push(value);
      }
    };
    const differ = (what: string, [a, b]: Seen[]): string | undefined => {
      compared.runs += 2;
      compared.numbers += a.length;
      const at = a.findIndex((x, i) =>
        typeof x === 'number' && typeof b[i] === 'number' ? !same(x, b[i]) : x !== b[i],
      );
      return at < 0 && a.length === b.length
        ? undefined
        : `${what}: number ${at} of ${a.length} (${b.length}) is ${a[at]}, and ${b[at]} by generated code`;
    };

    let found = differ('to the end', watch(all));
    if (toTheEnd) {
      return found;
    }
    const last = new Map<string, number>();
    const numbers = names.filter((name) => {
      // What takes a value is a number of the model.
      const sim = backend.simNew(model);
      try {
        backend.simRunTo(sim, -Infinity);
        const value = backend.simGetValue(sim, name);
        backend.simSetValue(sim, name, value);
        last.set(name, value);
        return true;
      } catch {
        return false;
      } finally {
        backend.simDispose(sim);
      }
    });
    for (const third of [0, 1, 2]) {
      found ??= differ(
        `with numbers changed (${third})`,
        watch((sim, seen) => {
          numbers.forEach((name, i) => {
            if (i % 3 === third) {
              backend.simSetValue(sim, name, last.get(name)! * 1.1 + 0.01 * third);
            }
          });
          all(sim, seen);
        }),
      );
    }
    const { startTime, endTime } = JSON.parse(new TextDecoder().decode(backend.modelGetSimSpecsJson(model))) as {
      startTime: number;
      endTime: number;
    };
    found ??= differ(
      'on its way',
      watch((sim, seen) => {
        const read = () => names.forEach((name) => seen.push(backend.simGetValue(sim, name)));
        for (let round = 0; round < 2; round++) {
          for (const part of [0.3, 0.6]) {
            backend.simRunTo(sim, startTime + (endTime - startTime) * part);
            read();
            numbers.forEach((name, i) => {
              if (i % 4 === round) {
                backend.simSetValue(sim, name, last.get(name)! * (1 + part) + 0.5);
              }
            });
            read();
          }
          all(sim, seen);
          backend.simReset(sim);
        }
      }),
    );
    return found;
  } finally {
    backend.projectDispose(project);
    generateWhen('worth it');
  }
}

function runOne(
  backend: DirectBackend,
  model: ModelHandle,
  how: 'never' | 'always',
  what: (sim: SimHandle, seen: Seen) => void,
): Seen {
  generateWhen(how);
  const sim = backend.simNew(model);
  const seen: Seen = [];
  try {
    what(sim, seen);
  } catch (e) {
    // A run that cannot go on says so either way.
    seen.push(String(e));
  } finally {
    backend.simDispose(sim);
  }
  return seen;
}
