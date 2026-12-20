// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import Button from './components/Button';
import { Dialog, DialogActions, DialogContent, DialogContentText, DialogTitle } from './components/Dialog';

/** What a person should know of a download. */
export interface DownloadReport {
  /** Whether they have the file. */
  readonly downloaded: boolean;
  readonly notes: readonly string[];
}

interface DownloadNotesProps {
  report: DownloadReport | undefined;
  onClose: () => void;
}

// The engine's messages are phrases, with no capital and no full stop.
const sentence = (note: string): string =>
  `${note.charAt(0).toUpperCase()}${note.slice(1)}${/[.!?]$/.test(note) ? '' : '.'}`;

/**
 * What came of a download, until the person has read it: that the file lost what
 * was in the one they imported, or that there is none. A toast would be gone too
 * soon, and it lies behind the menu that the download was asked for in.
 */
export function DownloadNotes({ report, onClose }: DownloadNotesProps): React.ReactElement {
  return (
    <Dialog open={report !== undefined} onClose={onClose} aria-labelledby="download-notes-title">
      <DialogTitle id="download-notes-title">
        {report?.downloaded === false ? 'Nothing was downloaded' : 'About the file you downloaded'}
      </DialogTitle>
      <DialogContent>
        {report?.notes.map((note) => (
          <DialogContentText key={note}>{sentence(note)}</DialogContentText>
        ))}
      </DialogContent>
      <DialogActions>
        <Button onClick={onClose}>OK</Button>
      </DialogActions>
    </Dialog>
  );
}
