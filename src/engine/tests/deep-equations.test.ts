// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// One equation that is nested too deeply must not break the engine: a stack that
// overflows in a wasm module leaves its memory as it was in the middle of a call,
// and nothing works after that. The parsers have limits, and these hold only as
// long as all that is done with an equation fits: in the module's own stack, whose
// size build.sh sets, and in the browser's, which nobody here can.

import { execFileSync } from 'node:child_process';
import * as path from 'node:path';

import { it, expect } from '@rstest/core';

/** What a worker has in Chrome, in KB: as deep as JavaScript goes there. */
const BROWSERS_STACK = 500;

it('takes the deepest equations on the stack of a browser, and refuses deeper ones', () => {
  const child = path.join(__dirname, 'deep-equations.child.mjs');
  const out = execFileSync(process.execPath, [`--stack-size=${BROWSERS_STACK}`, child], { encoding: 'utf8' });
  const rows = out.trim().split('\n');
  expect(rows).toHaveLength(18);
  for (const row of rows) {
    const [, form, deepest, beyond, after] = /^\S+ (.+) (\d+) (\S+) (\S+)$/.exec(row) ?? [];
    // A chain of any length is one deep.
    const isChain = form === 'sums' || form === 'conditions';
    expect([row, beyond, after]).toEqual([row, isChain ? 'fine' : 'refused', 'well']);
    expect(Number(deepest)).toBeGreaterThanOrEqual(form === 'subscripts' ? 45 : 95);
  }
}, 60_000);
