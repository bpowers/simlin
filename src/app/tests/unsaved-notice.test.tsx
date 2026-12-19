// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import { describe, it, expect, afterEach } from '@rstest/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';

import { discard, projectLeft, setUnsaved, whenClosed, type KeptProject } from '@simlin/diagram/unsaved-projects';

import { UnsavedNotice } from '../UnsavedNotice';

const work = {
  data: new Uint8Array([1]),
  version: 1,
  serverCopy: { stored: new Uint8Array([0]), inDoubt: true },
};

async function left(username: string, projectName: string, rest: Pick<KeptProject, 'reason' | 'work'>): Promise<void> {
  const path = `${username}/${projectName}`;
  const project = { path, username, projectName };
  setUnsaved(project, true);
  projectLeft(project, Promise.resolve({ ...project, ...rest }));
  await act(() => whenClosed(path));
}

describe('the notice of what is not saved', () => {
  afterEach(() => ['me/fish', 'me/lost', 'you/secret'].forEach(discard));

  for (const [reason, why] of [
    ['conflict', 'changed somewhere else'],
    ['unauthorized', 'session has expired'],
    ['too-large', 'too large'],
    ['lost', 'connection to the server was lost'],
    ['other', 'did not reach the server, or it could not save'],
  ] as const) {
    it(`says why (${reason}), and leads back`, async () => {
      render(<UnsavedNotice user="me" />);
      expect(screen.queryByRole('alert')).toBeNull();
      await left('me', 'fish', { reason, work });
      const notice = screen.getByRole('alert');
      const isIt = reason === 'lost' ? 'may not be' : 'are not';
      expect(notice.textContent).toContain(`Your last changes to fish ${isIt} saved`);
      expect(notice.textContent).toContain(why);
      expect(within(notice).getByRole('link').getAttribute('href')).toBe('/me/fish');
      fireEvent.click(within(notice).getByRole('button', { name: 'Discard them' }));
      expect(screen.queryByRole('alert')).toBeNull();
    });
  }

  it('has no way back to a change that is lost, and shows no one the projects of another', async () => {
    render(<UnsavedNotice user="me" />);
    await left('you', 'secret', { reason: 'other', work });
    await left('me', 'lost', { reason: 'other' });
    const notice = screen.getByRole('alert');
    expect(notice.textContent).toContain('They are lost.');
    expect(within(notice).queryByRole('link')).toBeNull();
    fireEvent.click(within(notice).getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
