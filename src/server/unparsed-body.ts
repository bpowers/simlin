// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { NextFunction, Request, Response } from 'express';

/**
 * Takes the text of a request out of the error that says it does not parse.
 *
 * body-parser keeps it there, as `body`, and Express prints an error whole: the
 * project that a person was saving, or the token they signed in with, would
 * stand in the log. To be mounted right after the parsers.
 */
export function forgetUnparsedBody(err: unknown, _req: Request, _res: Response, next: NextFunction): void {
  if (typeof err === 'object' && err !== null && 'body' in err) {
    delete err.body;
  }
  next(err);
}
