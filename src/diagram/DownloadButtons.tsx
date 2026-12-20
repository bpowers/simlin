// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import type { ModelFileExtension } from '@simlin/core/model-file';

import Button from './components/Button';
import { CloudDownloadIcon } from './components/icons';

import styles from './DownloadButtons.module.css';

/** The file that was imported, as a download with the person's changes in it. */
export interface ImportedDownload {
  readonly extension: ModelFileExtension;
  /** Settles once the file is with the browser, or the person was told why not. */
  readonly download: () => Promise<void>;
}

interface DownloadButtonsProps {
  onDownloadXmile: () => void;
  /** Left out where there is no such file, or none a project can be saved into. */
  imported?: ImportedDownload;
}

/** The files a person can have of the project: their own if there is one, and a new XMILE file. */
export function DownloadButtons({ onDownloadXmile, imported }: DownloadButtonsProps): React.ReactElement {
  const [preparing, setPreparing] = React.useState(false);
  const noteId = React.useId();

  if (imported === undefined) {
    return (
      <Button
        className={styles.download}
        variant="contained"
        color="primary"
        size="large"
        startIcon={<CloudDownloadIcon />}
        onClick={onDownloadXmile}
      >
        Download model
      </Button>
    );
  }

  const downloadImported = async (): Promise<void> => {
    if (preparing) {
      return;
    }
    setPreparing(true);
    try {
      await imported.download();
    } finally {
      setPreparing(false);
    }
  };

  // Not disabled while it is prepared: that would take the keyboard's focus.
  return (
    <>
      <Button
        className={styles.download}
        variant="contained"
        color="primary"
        size="large"
        startIcon={<CloudDownloadIcon />}
        aria-describedby={noteId}
        onClick={() => void downloadImported()}
      >
        {preparing ? 'Preparing download…' : 'Download model'}
      </Button>
      <p id={noteId} className={styles.note}>
        The .{imported.extension} file you imported, with your changes
      </p>
      <Button className={styles.downloadXmile} variant="outlined" color="primary" onClick={onDownloadXmile}>
        Download as new XMILE file
      </Button>
    </>
  );
}
