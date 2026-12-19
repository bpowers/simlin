// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Run class for completed simulation results.
 *
 * A Run holds the time series of every variable and the overrides used. Its loops
 * and links are worked out when they are asked for, from the simulation that it is
 * of: on a large model they take longer than the run, and the editor makes a run
 * after every edit and reads neither.
 */

import { Link, LoopList } from './types';

/**
 * What a Run asks for its loops and links, and what it lets go of with them.
 */
export interface RunSource {
  loops(): Promise<LoopList>;
  links(): Promise<readonly Link[]>;
  dispose(): Promise<void>;
}

/**
 * Data needed to construct a Run.
 */
export interface RunData {
  varNames: string[];
  results: Map<string, Float64Array>;
  stepCount: number;
  overrides: Record<string, number>;
  source: RunSource;
}

/**
 * Results of a completed simulation run.
 *
 * Its series are its own. A run of `Model.run()` keeps the simulation that it is of,
 * whose results are in wasm memory, until it is disposed or collected: dispose one
 * whose loops nobody will ask for.
 */
export class Run {
  private _varNames: string[];
  private _results: Map<string, Float64Array>;
  private _loops: Promise<LoopList> | undefined;
  private _links: Promise<readonly Link[]> | undefined;
  private _source: RunSource;
  private _stepCount: number;
  private _overrides: Record<string, number>;

  /**
   * Create a Run from pre-collected simulation data.
   * This is internal - use Sim.getRun() or Model.run() instead.
   */
  constructor(data: RunData) {
    this._varNames = data.varNames;
    this._results = data.results;
    this._source = data.source;
    this._stepCount = data.stepCount;
    this._overrides = { ...data.overrides };
  }

  /**
   * The overrides applied to this simulation run.
   */
  get overrides(): Record<string, number> {
    return { ...this._overrides };
  }

  /**
   * Variable names in this run.
   */
  get varNames(): readonly string[] {
    return this._varNames;
  }

  /**
   * Get the time series for all variables. The arrays are parts of one buffer:
   * to keep one of them without the rest, copy it.
   * @returns Map of variable name to Float64Array
   */
  get results(): ReadonlyMap<string, Float64Array> {
    return this._results;
  }

  /**
   * Get the time series for a specific variable.
   * @param name Variable name
   * @returns Float64Array with time series data
   */
  getSeries(name: string): Float64Array {
    const series = this._results.get(name);
    if (!series) {
      throw new Error(`Variable '${name}' not found in run results`);
    }
    return series;
  }

  /**
   * Get the time array.
   */
  get time(): Float64Array {
    return this.getSeries('time');
  }

  /**
   * The feedback loops of the run, the most important first. They are worked out when
   * first asked for. `Model.loops()` has the model's without a run.
   */
  loops(): Promise<LoopList> {
    return (this._loops ??= this._source.loops());
  }

  /**
   * The links between variables, with their scores, worked out when first asked for.
   */
  links(): Promise<readonly Link[]> {
    return (this._links ??= this._source.links());
  }

  /**
   * Let go of the simulation that the loops and links are worked out from. The
   * series stay, and so do loops and links that were asked for before.
   */
  async dispose(): Promise<void> {
    await this._source.dispose();
  }

  /** `dispose` for a using statement: nobody waits for a worker's answer. */
  [Symbol.dispose](): void {
    this._source.dispose().catch((e) => console.warn('Run dispose failed:', e));
  }

  /**
   * Get the number of simulation steps.
   */
  get stepCount(): number {
    return this._stepCount;
  }
}
