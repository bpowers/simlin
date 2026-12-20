// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** A project of the server's in someone's page: what is seen until it is drawn, and when it cannot be. How it looks is in the app's `embed.spec.ts`. */

import { describe, it, expect, afterEach, beforeAll, rs } from '@rstest/core';

import * as React from 'react';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';

import { fromUint8Array } from '@simlin/core/base64';
import { Project } from '@simlin/engine';

import { HostedDiagram } from '../HostedDiagram';
import { PROJECT } from './support/behaviour-project';
import { installBrowser, resizeTo } from './support/browser';
import { loadEngine } from './support/engine';

describe('a hosted diagram', () => {
  beforeAll(async () => {
    await loadEngine();
  });
  afterEach(() => {
    cleanup();
    rs.restoreAllMocks();
  });

  const show = (): ReturnType<typeof render> =>
    render(<HostedDiagram username="alice" projectName="climate" baseURL="https://app.example" />);
  /** Has the server answer once it is told to. */
  function server(): { asked: ReturnType<typeof rs.spyOn>; answer: (status: number, body?: object) => Promise<void> } {
    let settle!: (response: Response) => void;
    const answered = new Promise<Response>((resolve) => {
      settle = resolve;
    });
    const asked = rs.spyOn(globalThis, 'fetch').mockReturnValue(answered);
    return {
      asked,
      answer: (status, body = {}) => act(async () => settle({ status, json: async () => body } as unknown as Response)),
    };
  }

  it('says that it loads, asks once, and draws the project', async () => {
    installBrowser();
    resizeTo(700, 400);
    const { asked, answer } = server();
    const { container } = show();
    expect(screen.getByRole('progressbar')).not.toBeNull();
    expect(container.querySelector('.loading')).not.toBeNull();
    const project = await Project.openJson(JSON.stringify(PROJECT));
    const pb = fromUint8Array(await project.serializeProtobuf());
    await project.dispose();
    // A project that was kept before the server counted versions is at 0.
    await answer(200, { pb, version: 0 });
    await waitFor(() => expect(container.querySelector('canvas')).not.toBeNull());
    expect([...container.querySelectorAll('li')].map((li) => li.textContent)).toContain('A, stock');
    expect(container.querySelector('.loading')).toBeNull();
    expect(asked.mock.calls).toEqual([['https://app.example/api/projects/alice/climate']]);
  });

  it('says in its own place, and not over the page, that it cannot be loaded', async () => {
    const { answer } = server();
    const { container } = show();
    await answer(404);
    expect(screen.getByRole('alert').textContent).toContain('unable to load');
    expect(container.querySelector('.loading')!.contains(screen.getByRole('alert'))).toBe(true);
  });

  it('that is gone before the server answers shows nothing', async () => {
    const said = rs.spyOn(console, 'error').mockImplementation(() => {});
    const { answer } = server();
    const { container, unmount } = show();
    unmount();
    await answer(404);
    expect(container.innerHTML).toBe('');
    expect(said).not.toHaveBeenCalled();
  });
});
