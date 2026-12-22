// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import type { AddressInfo } from 'node:net';
import { inspect } from 'node:util';

import { describe, expect, it } from '@rstest/core';
import express, { type NextFunction, type Request, type Response } from 'express';

import { forgetUnparsedBody } from '../unparsed-body';

describe('a body that does not parse', () => {
  it('is answered with a 400, and is not in the error that Express prints', async () => {
    let printed: unknown;
    const app = express();
    app.use(express.json());
    app.use(forgetUnparsedBody);
    app.use((err: unknown, _req: Request, _res: Response, next: NextFunction) => {
      printed = err;
      next(err);
    });
    const server = app.listen(0, '127.0.0.1');
    try {
      await new Promise((resolve) => server.once('listening', resolve));
      const response = await fetch(`http://127.0.0.1:${(server.address() as AddressInfo).port}/session`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: `{"padding": "${'-'.repeat(200)}", "idToken": "a-secret-token"`,
      });
      expect(response.status).toBe(400);
    } finally {
      server.closeAllConnections();
      await new Promise((resolve) => server.close(resolve));
    }

    expect(inspect(printed)).toContain('SyntaxError');
    expect(inspect(printed)).not.toContain('a-secret-token');
  });
});
