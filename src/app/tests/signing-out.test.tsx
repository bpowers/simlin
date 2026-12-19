// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import { describe, it, expect, afterEach, beforeEach, rs } from '@rstest/core';
import { act, fireEvent, render, screen } from '@testing-library/react';

import {
  discard,
  notSaved,
  projectLeft,
  setUnsaved,
  whenClosed,
  type KeptProject,
} from '@simlin/diagram/unsaved-projects';

import { PatienceMs, SigningOut } from '../SigningOut';

const fish = { path: 'me/fish', username: 'me', projectName: 'fish' };
const kept: KeptProject = {
  ...fish,
  reason: 'other',
  work: { data: new Uint8Array([1]), version: 1, serverCopy: { stored: new Uint8Array([0]), inDoubt: true } },
};

/** Leaves a project that is being saved; what it gives ends that, well or not. */
function leave(): (failed?: KeptProject) => Promise<void> {
  let end!: (failed: KeptProject | undefined) => void;
  setUnsaved(fish, true);
  projectLeft(fish, new Promise((resolve) => (end = resolve)));
  return (failed) =>
    act(async () => {
      end(failed);
      await whenClosed(fish.path);
    });
}

describe('signing out with changes that are not saved', () => {
  let went: string[];
  const open = (): void =>
    void render(<SigningOut onSignOut={() => went.push('signed out')} onStay={() => went.push('stayed')} />);
  const says = (): string => screen.getByRole('dialog').textContent!;
  const press = (name: string): void => void fireEvent.click(screen.getByRole('button', { name }));

  beforeEach(() => {
    went = [];
    rs.useFakeTimers();
  });
  afterEach(() => {
    rs.useRealTimers();
    discard(fish.path);
  });

  it('says that it is saving, and signs out when that is done', async () => {
    const end = leave();
    open();
    expect(says()).toContain('Saving your last changes');
    expect(says()).toContain('fish');
    expect(screen.queryByRole('button', { name: 'Sign out without them' })).toBeNull();
    await end();
    expect(went).toEqual(['signed out']);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('asks as soon as they could not be saved, and leaves them as they are for a person who stays', async () => {
    const end = leave();
    open();
    await end(kept);
    expect(says()).toContain('Your last changes to fish could not be saved');
    press('Stay signed in');
    expect(went).toEqual(['stayed']);
    expect(notSaved().kept).toEqual([kept]);
  });

  it('asks when it takes long, and still goes when they are saved after all', async () => {
    const end = leave();
    open();
    act(() => void rs.advanceTimersByTime(PatienceMs - 1));
    expect(says()).toContain('Saving your last changes');
    act(() => void rs.advanceTimersByTime(1));
    expect(says()).toContain('Your last changes to fish are not saved yet');
    await end();
    expect(went).toEqual(['signed out']);
  });

  it('signs out without them, and forgets them, when the person says so', async () => {
    const end = leave();
    open();
    act(() => void rs.advanceTimersByTime(PatienceMs));
    press('Sign out without them');
    expect(went).toEqual(['signed out']);
    await end(kept);
    expect(notSaved()).toEqual({ saving: [], kept: [] });
  });

  it('does not ask for what is lost already', async () => {
    const end = leave();
    open();
    await end({ ...fish, reason: 'other' });
    expect(went).toEqual(['signed out']);
  });
});
