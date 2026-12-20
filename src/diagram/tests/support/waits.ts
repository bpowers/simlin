// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { rs } from '@rstest/core';

/** What the page waits this long for or longer, in ms; a test lets the engine go on with shorter ones. */
const LONG = 150;

/**
 * Has the long waits of the page end when a test says so: by the clock on the
 * wall a test that waits a little longer can still look too soon, on a machine
 * that is busy. `rs.restoreAllMocks` undoes it.
 */
export function installWaits(): { readonly pass: (ms: number) => void } {
  const { setTimeout: start, clearTimeout: stop } = globalThis;
  const waiting = new Map<number, { readonly until: number; readonly call: () => void }>();
  let now = 0;
  // Below 0, where no real one is.
  let last = 0;
  rs.spyOn(globalThis, 'setTimeout').mockImplementation(((
    call: (...args: unknown[]) => void,
    ms = 0,
    ...args: unknown[]
  ) => {
    if (ms < LONG) {
      return start(call, ms, ...args);
    }
    waiting.set(--last, { until: now + ms, call: () => call(...args) });
    return last;
  }) as typeof setTimeout);
  rs.spyOn(globalThis, 'clearTimeout').mockImplementation(((id: number | undefined) => {
    if (id === undefined || !waiting.delete(id)) {
      stop(id);
    }
  }) as typeof clearTimeout);
  return {
    pass: (ms) => {
      const until = now + ms;
      for (;;) {
        const due = [...waiting].filter((wait) => wait[1].until <= until).sort((a, b) => a[1].until - b[1].until)[0];
        if (due === undefined) {
          break;
        }
        waiting.delete(due[0]);
        now = due[1].until;
        due[1].call();
      }
      now = until;
    },
  };
}
