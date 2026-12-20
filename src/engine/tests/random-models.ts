// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Random small models of what generated code does otherwise than the interpreter: every
 * operation, on numbers that are odd; choices in choices; tables of each kind, some with
 * the same points; values that more than one equation has; arrays a little smaller and
 * larger than what is worked out an element at a time; and conveyors among them, whose runs
 * may stop on the way.
 */

/** Numbers that look random and are the same every time. */
class Random {
  private state: number;

  constructor(seed: number) {
    this.state = (seed * 0x9e3779b1) >>> 0 || 1;
  }

  below(n: number): number {
    this.state ^= this.state << 13;
    this.state ^= this.state >>> 17;
    this.state ^= this.state << 5;
    this.state >>>= 0;
    return this.state % n;
  }

  oneIn(n: number): boolean {
    return this.below(n) === 0;
  }

  pick<T>(from: readonly T[]): T {
    return from[this.below(from.length)];
  }
}

const NUMBERS = [
  '0',
  '1',
  '2',
  '3',
  '-1',
  '0.5',
  '0.1',
  '1e-17',
  '-0.0',
  '1e300',
  '-2.5',
  '7',
  '1e-9',
  '(1/0)',
  '(0/0)',
];
/** Numbers that are equal to one an equation is likely to have, and are not it. */
const NEAR = ['(0.1 + 0.2)', '(1 + 2e-16)', '(1e-16 * TIME)', '(3 - 4e-16)', '(1 / 0 - TIME)'];
const PLAIN = ['1', '2', '3', '0.5', '-1', '0.1', '7', '-2.5'];
const UNARY = 'ABS ARCCOS ARCSIN ARCTAN COS COSH EXP INT LN LOG10 ROUND SIGN SIN SINH SQRT TAN TANH TRUNC'.split(' ');
const BINARY = ['+', '-', '*', '/', '+', '-', '*', '^', 'MOD', '=', '<>', '<', '<=', '>', '>=', 'AND', 'OR'];
const CALLS = ['MAX', 'MIN', 'QUANTUM', 'REM', 'SAFEDIV'];
const LOOKUPS = ['LOOKUP', 'LOOKUP', 'LOOKUP', 'LOOKUP_FORWARD', 'LOOKUP_BACKWARD', 'LOOKUP_EXTRAPOLATE'];
const REDUCERS = ['SUM', 'MEAN', 'MIN', 'MAX', 'PROD', 'STDDEV'];
const TABLES = ['t0', 't1', 't2', 't3'];

interface Variable {
  name: string;
  dims: string[];
}

class Writer {
  private readonly random: Random;
  private readonly size: number;
  /** What an equation can read: the variables before it. */
  private readonly known: Variable[] = [];
  /** Parts of equations over some dimensions, for others to have too. */
  private readonly parts: { text: string; dims: string }[] = [];
  private readonly auxiliaries: object[] = [];
  private readonly stocks: object[] = [];
  private readonly flows: object[] = [];

  constructor(seed: number) {
    this.random = new Random(seed);
    this.size = this.random.pick([2, 3, 7, 7, 15, 16, 17, 33, 63, 64, 65, 80]);
  }

  /** A read of a variable where an equation is over some dimensions. */
  private read(v: Variable, dims: string[]): string {
    if (v.dims.length === 0) {
      return v.name;
    }
    const at = v.dims.map((d) =>
      dims.includes(d) && !this.random.oneIn(6)
        ? d
        : // One that the model works out, and may be past the end.
          this.random.pick(['1', '2', '2', 'TIME', `k0 + 1`, `ABS(${dims[0] ?? 'k1'} - 2)`]),
    );
    return `${v.name}[${at.join(',')}]`;
  }

  private leaf(dims: string[]): string {
    const { random } = this;
    if (random.oneIn(4)) {
      return random.pick(random.pick([NUMBERS, NEAR, PLAIN, PLAIN, PLAIN]));
    }
    if (random.oneIn(6)) {
      return random.pick(['TIME', 'TIME', 'DT', 'SAVEPER', ...dims]);
    }
    return this.known.length === 0 ? '1' : this.read(random.pick(this.known), dims);
  }

  private part(depth: number, dims: string[]): string {
    const { random } = this;
    if (depth === 0) {
      return this.leaf(dims);
    }
    const shared = this.parts.filter((p) => p.dims === dims.join());
    if (shared.length > 0 && random.oneIn(6)) {
      return random.pick(shared).text;
    }
    const x = () => this.part(depth - 1 - random.below(2) * +(depth > 1), dims);
    const text = this.made(x, dims);
    this.parts.push({ text, dims: dims.join() });
    return text;
  }

  private made(x: () => string, dims: string[]): string {
    const { random } = this;
    switch (random.below(16)) {
      case 0:
      case 1:
        return `${random.pick(UNARY)}(${x()})`;
      case 2:
        return `(IF ${x()} THEN ${x()} ELSE ${x()})`;
      case 3:
        return `(IF ${x()} ${random.pick(['>', '=', '<', 'AND'])} ${x()} THEN ${x()} ELSE ${x()})`;
      case 4:
        return `${random.pick(CALLS)}(${x()}, ${x()})`;
      case 5:
        return `${random.pick(LOOKUPS)}(${random.pick(TABLES)}, ${x()})`;
      case 6:
        return `NOT (${x()})`;
      case 7:
        return random.pick([
          () => `STEP(${x()}, ${x()})`,
          () => `PULSE(${x()}, 1, 2)`,
          () => `RAMP(${x()}, 1, 3)`,
          () => `SSHAPE(${x()}, ${x()}, ${x()})`,
          () => `SAFEDIV(${x()}, ${x()}, ${x()})`,
        ])();
      case 8:
        return this.reduction(dims);
      case 9:
        return `(${x()} ^ 2)`;
      case 10:
        return random.oneIn(2) ? `PREVIOUS(${x()}, 1)` : `SMTH1(${x()}, 3)`;
      case 11:
        return `(${x()} ${random.pick(['=', '<>'])} ${random.pick([...PLAIN, ...NUMBERS])})`;
      default:
        return `(${x()} ${random.pick(BINARY)} ${x()})`;
    }
  }

  /** Something of all the elements of an array along its last dimension. */
  private reduction(dims: string[]): string {
    const { random } = this;
    const arrays = this.known.filter((v) => v.dims.length > 0 && v.dims.slice(0, -1).every((d) => dims.includes(d)));
    if (arrays.length === 0) {
      return this.leaf(dims);
    }
    const all = (v: Variable) => `${v.name}[${[...v.dims.slice(0, -1), '*'].join(',')}]`;
    const a = random.pick(arrays);
    const b = random.pick(arrays.filter((v) => v.dims.at(-1) === a.dims.at(-1)));
    if (random.oneIn(4)) {
      const action = random.oneIn(3) ? 'action' : String(random.below(12));
      return `VECTOR SELECT(${all(a)}, ${all(b)}, -1, ${action}, 0)`;
    }
    const of = random.pick([all(a), `${all(a)} * ${all(b)}`, `ABS(${all(a)}) + ${all(b)}`, `${all(a)} > ${all(b)}`]);
    return `${random.pick(REDUCERS)}(${of})`;
  }

  private add(name: string, dims: string[], rest: object): void {
    this.known.push({ name, dims });
    this.auxiliaries.push({ name, ...rest });
  }

  /** An auxiliary over some dimensions, by an equation for each element or one for all. */
  private value(name: string, dims: string[], equation: () => string): void {
    if (dims.length === 0) {
      return this.add(name, dims, { equation: equation() });
    }
    const alone = dims.length === 1 && dims[0] === 'E' && this.random.oneIn(2);
    const elements = alone ? [1, 2, 3].map((e) => ({ subscript: String(e), equation: equation() })) : undefined;
    const all = elements === undefined ? equation() : undefined;
    this.add(name, dims, { arrayedEquation: { dimensions: dims, equation: all, elements } });
  }

  /** A conveyor with a leak, by what flows in and how long it rides. */
  private conveyor(i: number, dims: string[]): void {
    const { random } = this;
    const [belt, inflow, leak, outflow] = ['b', 'in', 'lost', 'out'].map((name) => `${name}${i}`);
    const over = (equation: string) =>
      dims.length === 0 ? { equation } : { arrayedEquation: { dimensions: dims, equation } };
    const text = () => this.part(1 + random.below(2), dims);
    this.flows.push({ name: inflow, ...over(`MAX(0, MIN(99, ${text()}))`) });
    const zone = random.oneIn(3) ? { zoneStart: '0.5' } : {};
    this.flows.push({ name: leak, ...over(`0.2 + ${text()} / 100`), compat: { leakage: zone } });
    this.flows.push({ name: outflow, ...over('') });
    // Some of these are no time to ride for, now or later.
    const transitTime = random.pick(['1', '2', '2.5', 'k0 + 2', '3 - TIME / 2', `1 + MIN(9, ABS(${text()}))`]);
    const conveyor = {
      transitTime,
      ...(random.oneIn(3) && { capacity: `9 + ${text()}` }),
      ...(random.oneIn(3) && { exponentialLeak: true }),
    };
    const { equation: initialEquation, ...start } = over(random.pick(['0', '1', '7'])) as { equation?: string };
    this.stocks.push({
      name: belt,
      inflows: [inflow],
      outflows: [outflow, leak],
      ...(initialEquation && { initialEquation }),
      ...start,
      compat: { conveyor },
    });
    this.known.push(...[belt, inflow, leak, outflow].map((name) => ({ name, dims })));
  }

  write(): string {
    const { random } = this;
    const kind = random.pick(['continuous', 'continuous', 'discrete', 'extrapolate']);
    // The first two have their points at the same places.
    const xs = [[0, 1, 2.5, 4], [0, 1, 2.5, 4], [-1, 0, 0, 3], [2]];
    TABLES.forEach((name, i) => {
      const points = xs[i].map((x) => [x, Number(random.pick(['0', '1', '-2', '1e5', '0.3']))]);
      const graphicalFunction = { points, kind: i === 1 ? kind : 'continuous' };
      this.auxiliaries.push({ name, equation: '', graphicalFunction });
    });
    this.auxiliaries.push({ name: 'action', equation: String(random.below(11)) });
    for (let i = 0; i < 3; i++) {
      this.add(`k${i}`, [], { equation: random.pick(['0', '1', '2', '-0.5', '0.1', '1e-17', '3']) });
    }
    this.value('rows', ['D'], () => `(D * ${random.pick(PLAIN)} + ${random.pick(PLAIN)})`);
    this.value('cols', ['E'], () => random.pick(PLAIN));
    const shapes = [[], [], ['D'], ['D'], ['E'], ['E', 'D'], ['D', 'E']];
    const hasConveyors = random.oneIn(4);
    for (let i = 0; i < 4 + random.below(5); i++) {
      const dims = random.pick(shapes);
      if (hasConveyors && random.oneIn(3)) {
        this.conveyor(i, dims);
      } else if (random.oneIn(3)) {
        const name = `s${i}`;
        const flow = `f${i}`;
        this.known.push({ name, dims });
        this.value(flow, dims, () => this.part(1 + random.below(3), dims));
        const start = random.pick(PLAIN);
        this.stocks.push({
          name,
          inflows: [flow],
          outflows: [],
          ...(dims.length === 0
            ? { initialEquation: start }
            : { arrayedEquation: { dimensions: dims, equation: start } }),
        });
      } else if (random.oneIn(9) && dims.length === 1) {
        const of = random.pick(this.known.filter((v) => v.dims.join() === dims.join()));
        const order = random.pick(['VECTOR SORT ORDER', 'RANK']);
        this.value(`v${i}`, dims, () => `${order}(${of.name}[${dims[0]}], ${random.pick(['1', '0'])})`);
      } else {
        this.value(`v${i}`, dims, () => this.part(1 + random.below(5), dims));
      }
    }
    return JSON.stringify({
      name: 'random',
      simSpecs: {
        startTime: 0,
        endTime: 5,
        dt: random.pick(['1', '0.5']),
        saveStep: 1,
        // What is on a conveyor goes on by Euler's method alone.
        method: hasConveyors ? 'euler' : random.pick(['euler', 'euler', 'rk2', 'rk4']),
      },
      dimensions: [
        { name: 'D', size: this.size },
        { name: 'E', size: 3 },
      ],
      models: [{ name: 'main', stocks: this.stocks, flows: this.flows, auxiliaries: this.auxiliaries }],
    });
  }
}

/**
 * A model with an equation for each operation on each of some odd numbers, or on each two
 * of them: as numbers of the model, which code is not made for, and as they are written in
 * an equation, which it is.
 */
export function everyOperation(): string {
  const odd = '0 (0*-1) 1 -1 2 0.5 2.5 -2.5 0.3 1e-17 -1e-16 5e-324 1e300 (1/0) (-1/0) (0/0)'.split(' ');
  // The furthest number from 0 that is equal to it, and the next after that.
  odd.push('2.220446049250313e-16', '-2.220446049250313e-16', '2.2204460492503136e-16');
  odd.push('(0.1 + 0.2)', '(1 + 2e-16)', '(1 + 9e-16)', '(1 + 1e-14)', '(1e300 * (1 + 2e-16))', '2.7', '-3.2');
  const auxiliaries: object[] = [];
  const add = (equation: string) => auxiliaries.push({ name: `x${auxiliaries.length}`, equation });
  const names = odd.map((equation, i) => {
    auxiliaries.push({ name: `n${i}`, equation });
    return `n${i}`;
  });
  const points = [0, 1, 1, 2.5, 4].map((x, i) => [x, [-0, 3, 5, 5, 1e300][i]]);
  for (const kind of ['continuous', 'discrete', 'extrapolate']) {
    auxiliaries.push({ name: kind, equation: '', graphicalFunction: { points, kind } });
  }
  auxiliaries.push({ name: 'one', equation: '', graphicalFunction: { points: [[1, 7]], kind: 'continuous' } });
  // Tables of an array, for one to be picked as the model runs, and none past the last.
  const tables = [points, [[2, 1]], points.map(([x, y]) => [x / 2, -y])];
  const curves = tables.map((points, i) => ({
    subscript: String(i + 1),
    equation: '',
    graphicalFunction: { points, kind: ['continuous', 'continuous', 'extrapolate'][i] },
  }));
  auxiliaries.push({ name: 'curves', arrayedEquation: { dimensions: ['Curve'], elements: curves } });
  auxiliaries.push({ name: 'nth', equation: '1 + TIME' });
  // Not known before the run, which would leave nothing to work out; and a number times 1
  // is the same number.
  auxiliaries.push({ name: 'unit', equation: '1 + TIME - TIME' });
  for (const a of names) {
    for (const f of [...UNARY, 'NOT']) {
      add(`${f}(${a} * unit)`);
    }
    for (const f of new Set(LOOKUPS)) {
      for (const table of ['continuous', 'discrete', 'extrapolate', 'one']) {
        add(`${f}(${table}, ${a} * unit)`);
      }
      add(`${f}(curves[nth], ${a} * unit)`);
    }
    for (const b of [...names, ...odd.filter((n) => !n.startsWith('('))]) {
      for (const op of new Set(BINARY)) {
        add(`(${a} * unit) ${op} ${b}`);
      }
      for (const f of CALLS) {
        add(`${f}(${a} * unit, ${b})`);
      }
      // An arm that another equation has too, or that holds still, is worked out before.
      add(`IF ${a} * unit THEN ${b} * TIME - ${a} / 7 ELSE SQRT(${b}) + ${a} * 5 - TIME`);
      add(`IF ${a} * unit > ${b} THEN ${b} ELSE ${a}`);
      add(`STEP(${a} * unit, ${b}) + RAMP(${a}, ${b}, 2) + SAFEDIV(${a}, ${b}, TIME)`);
      add(`PULSE(${a}, ${b}, 2) + SSHAPE(${a} * unit, ${b}, 1)`);
    }
  }
  // Every number in an array, for what makes one of many.
  const elements = odd.map((equation, i) => ({ subscript: String(i + 1), equation: `${equation} * unit` }));
  auxiliaries.push({ name: 'all', arrayedEquation: { dimensions: ['Odd'], elements } });
  for (const f of REDUCERS) {
    add(`${f}(all[*])`);
    for (let i = 1; i < odd.length; i++) {
      add(`${f}(all[${i}:${i + 1}])`);
    }
  }
  for (let action = 0; action < 12; action++) {
    add(`VECTOR SELECT(all[*], all[*], 9, ${action}, 0)`);
    add(`VECTOR SELECT(all[1:2], all[2:3], 9, ${action}, 0) + VECTOR SELECT(all[3:4], all[4:5], 9, ${action}, 0)`);
  }
  return JSON.stringify({
    name: 'operations',
    simSpecs: { startTime: 0, endTime: 3, dt: '1' },
    dimensions: [
      { name: 'Odd', size: odd.length },
      { name: 'Curve', size: 3 },
    ],
    models: [{ name: 'main', stocks: [], auxiliaries }],
  });
}

/** The random model of a seed, as a project file. */
export function randomModel(seed: number): string {
  return new Writer(seed).write();
}
