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

/** How much was compared. */
export interface Compared {
  /**
   * The models that run, those of them that code was made for, those that need none
   * since nothing in them changes from step to step, and their edits.
   */
  models: number;
  generated: number;
  still: number;
  edits: number;
  /** The runs that a conveyor stopped. */
  stopped: number;
  runs: number;
  numbers: number;
}

/** A variable in a project's file, as far as an edit of it goes. */
interface Written {
  name: string;
  equation?: string;
  arrayedEquation?: { equation?: string; elements?: Written[] };
  graphicalFunction?: { points?: [number, number][]; yPoints?: number[] };
}

/**
 * A variable as a person may leave it: with another number in its equation, as a number
 * or no number any more, or with another point in its table.
 */
function edited(variable: Written, how: number): Written {
  const of = (equation: string | undefined): string | undefined => {
    if (!equation) {
      return equation;
    }
    const number = /(?<![\w."])\d+(\.\d+)?(?![\w."])/;
    return how === 0 && number.test(equation)
      ? equation.replace(number, (n) => String(Number(n) * 1.5 + 1))
      : how === 1 && Number.isNaN(Number(equation))
        ? '2.5'
        : `(${equation}) * 1.25 + TIME / 64`;
  };
  const { arrayedEquation: array, graphicalFunction: table } = variable;
  return {
    ...variable,
    equation: of(variable.equation),
    ...(array && {
      arrayedEquation: {
        ...array,
        equation: of(array.equation),
        elements: array.elements?.map((element) => edited(element, how)),
      },
    }),
    ...(table && {
      graphicalFunction: {
        ...table,
        points: table.points?.map(([x, y], i): [number, number] => [x, i === how ? y + 1 : y]),
        yPoints: table.yPoints?.map((y, i) => (i === how ? y + 1 : y)),
      },
    }),
  };
}

/**
 * Edits a variable of the main model, if the project still runs with it so: an auxiliary,
 * and in the end what the leaks of a conveyor take, which no equation has.
 */
function edit(backend: DirectBackend, project: ProjectHandle, how: number): boolean {
  const { models } = JSON.parse(new TextDecoder().decode(backend.projectSerializeJson(project, 0))) as {
    models: {
      name: string;
      auxiliaries?: Written[];
      stocks?: { compat?: { conveyor?: { exponentialLeak?: boolean } } }[];
    }[];
  };
  const main = models.find((model) => model.name === 'main') ?? models[0];
  const conveyor = main.stocks?.find((stock) => stock.compat?.conveyor);
  const all = main.auxiliaries ?? [];
  let op;
  if (how === 2 && conveyor?.compat?.conveyor) {
    const { compat } = conveyor;
    const exponentialLeak = !compat.conveyor!.exponentialLeak;
    const stock = { ...conveyor, compat: { ...compat, conveyor: { ...compat.conveyor, exponentialLeak } } } as never;
    op = { type: 'upsertStock' as const, payload: { stock } };
  } else if (all.length > 0) {
    // One from each third of them.
    const aux = edited(all[Math.floor(((how + 0.5) / 3) * all.length)], how) as never;
    op = { type: 'upsertAux' as const, payload: { aux } };
  } else {
    return false;
  }
  const patch = { models: [{ name: main.name, ops: [op] }] };
  try {
    backend.projectApplyPatch(project, patch, false, false);
  } catch {
    return false;
  }
  return backend.projectIsSimulatable(project, null);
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
 * what it is. It runs to its end, and unless that is all: with a third of its numbers
 * changed, each third in turn; on its way it stops, is read, is given other numbers and
 * goes on, and is made again after a reset; and after each of three edits, when most of
 * its code is what it was. Null if the project does not run.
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
      try {
        backend.simRunToEnd(sim);
      } catch (e) {
        // A conveyor can stop a run on its way, which then has the rows up to there; or
        // as it starts, and then it has none.
        seen.push(String(e));
        compared.stopped++;
      }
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

    const { Module } = WebAssembly;
    let made = 0;
    WebAssembly.Module = new Proxy(Module, {
      construct(target, args: [BufferSource]) {
        made++;
        return new target(...args);
      },
    });
    let found: string | undefined;
    try {
      found = differ('to the end', watch(all));
    } finally {
      WebAssembly.Module = Module;
    }
    compared.models++;
    if (made > 0) {
      compared.generated++;
    } else if (isStill(backend, model)) {
      compared.still++;
    }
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
    for (const how of [0, 1, 2]) {
      if (found === undefined && edit(backend, project, how)) {
        compared.edits++;
        found = differ(`after an edit (${how})`, watch(all));
      }
    }
    return found;
  } finally {
    backend.projectDispose(project);
    generateWhen('worth it');
  }
}

/** Whether nothing in a model but its clock changes in a run. */
function isStill(backend: DirectBackend, model: ModelHandle): boolean {
  const sim = backend.simNew(model);
  try {
    backend.simRunToEnd(sim);
    const { varNames, stepCount, values } = backend.simGetResults(sim);
    return varNames.every((name, i) => {
      const series = values.subarray(i * stepCount, (i + 1) * stepCount);
      return name === 'time' || series.every((value) => same(value, series[0]));
    });
  } finally {
    backend.simDispose(sim);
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
