// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import { Link } from 'wouter';
import Button from '@simlin/diagram/components/Button';
import type { SaveErrorReason } from '@simlin/diagram/hosted-web-editor-core';
import { discard, notSaved, subscribe } from '@simlin/diagram/unsaved-projects';

import styles from './UnsavedNotice.module.css';

const WHY: Readonly<Record<SaveErrorReason, string>> = {
  conflict: 'The project was changed somewhere else meanwhile.',
  unauthorized: 'Your session has expired.',
  'too-large': 'The project is too large to save.',
  lost: 'The connection to the server was lost before it answered.',
  other: 'They did not reach the server, or it could not save them.',
};

/**
 * The projects of the signed-in user that were left and could not be saved,
 * with the way back to them. Opened again, each has its changes and is saved
 * anew, and the editor says what stands in the way.
 */
export function UnsavedNotice({ user }: { user: string }): React.JSX.Element {
  const { kept } = React.useSyncExternalStore(subscribe, notSaved);
  const mine = kept.filter(({ username }) => username === user);
  return (
    <div className={styles.notices}>
      {mine.map(({ projectName, reason, path, work }) => (
        <div key={path} className={styles.notice} role="alert">
          <p className={styles.title}>
            Your last changes to {projectName} {reason === 'lost' ? 'may not be' : 'are not'} saved
          </p>
          <p className={styles.body}>
            {WHY[reason]} {work ? 'They are kept until you close this tab.' : 'They are lost.'}
          </p>
          <div className={styles.actions}>
            <Button size="small" color="inherit" onClick={() => discard(path)}>
              {work ? 'Discard them' : 'Close'}
            </Button>
            {work ? (
              <Link to={`/${user}/${projectName}`} className={styles.back}>
                Go back to them
              </Link>
            ) : null}
          </div>
        </div>
      ))}
    </div>
  );
}
