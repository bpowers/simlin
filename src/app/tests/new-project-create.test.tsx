// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What the new-project form says when the server does not create the project.
// The form is the real one; only the network is replaced.

import { afterEach, describe, expect, it, rs } from '@rstest/core';

import * as React from 'react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

import { NewProject } from '../NewProject';
import type { User } from '../User';

const json = (status: number, body: unknown) => ({ status, json: async () => body });
// What the body parser, a proxy, or a server that failed answers with.
const page = (status: number) => ({
  status,
  json: async () => {
    throw new SyntaxError('Unexpected token <');
  },
});

const ROWS = [
  {
    what: 'the reason the server gives',
    response: json(400, { error: 'project name already taken' }),
    message: 'project name already taken',
  },
  {
    what: 'that the project is too large',
    response: json(413, { error: 'this project is too large to save' }),
    message: 'this project is too large to save',
  },
  {
    what: 'that the project is too large, when the request never reached the server',
    response: page(413),
    message: 'this project is too large to save',
  },
  {
    what: 'that it failed, when the answer gives no reason',
    response: page(500),
    message: "We couldn't create your project (HTTP 500). Please try again.",
  },
];

describe('the new-project form says', () => {
  const originalFetch = globalThis.fetch;
  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
  });

  for (const { what, response, message } of ROWS) {
    it(what, async () => {
      globalThis.fetch = rs.fn().mockResolvedValue(response) as unknown as typeof fetch;
      const onProjectCreated = rs.fn();
      const user = { id: 'tester' } as unknown as User;
      const { container } = render(<NewProject user={user} onProjectCreated={onProjectCreated} />);
      fireEvent.change(screen.getByLabelText('Project Name'), { target: { value: 'Climate' } });
      fireEvent.click(screen.getByRole('button', { name: 'Create' }));
      await waitFor(() => {
        expect(container.querySelector('#new-project-error')!.textContent).toBe(message);
      });
      expect(onProjectCreated).not.toHaveBeenCalled();
    });
  }
});
