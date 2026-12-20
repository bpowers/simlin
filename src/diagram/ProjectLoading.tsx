// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import Button from './components/Button';
import CircularProgress from './components/CircularProgress';

import styles from './ProjectLoading.module.css';

interface ProjectLoadingProps {
  /** Lays it out in the host's place, which it is centered in. */
  className: string;
  /** Why the project could not be loaded; without it, it still loads. */
  failure: string | undefined;
}

/** What is seen where a hosted project will be. */
export function ProjectLoading({ className, failure }: ProjectLoadingProps): React.ReactElement {
  return (
    <div className={className}>
      {failure === undefined ? (
        <CircularProgress label="Loading model" />
      ) : (
        <div className={styles.errorBox} role="alert">
          <p className={styles.errorTitle}>We couldn&apos;t open this model</p>
          <p className={styles.errorMessage}>{failure}</p>
          <Button variant="contained" color="primary" onClick={() => window.location.reload()}>
            Reload
          </Button>
        </div>
      )}
    </div>
  );
}
