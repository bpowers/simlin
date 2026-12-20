// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

const OLD_DIAGRAM_EDITOR = 'simlin.oldDiagramEditor';

function choseOldDiagramEditor(): boolean {
  try {
    return window.localStorage.getItem(OLD_DIAGRAM_EDITOR) === 'on';
  } catch {
    // A browser can refuse storage altogether.
    return false;
  }
}

function rememberOldDiagramEditor(on: boolean): void {
  try {
    if (on) {
      window.localStorage.setItem(OLD_DIAGRAM_EDITOR, 'on');
    } else {
      window.localStorage.removeItem(OLD_DIAGRAM_EDITOR);
    }
  } catch {
    // It holds for this page.
  }
}

/**
 * Whether the person using this browser went back to the old diagram editor,
 * and what changes that: a host's `oldDiagramEditor` and
 * `onOldDiagramEditorChange` of the `Editor`. The browser remembers it.
 */
export function useOldDiagramEditor(): readonly [boolean, (on: boolean) => void] {
  const [on, setOn] = React.useState(choseOldDiagramEditor);
  const change = React.useCallback((next: boolean): void => {
    rememberOldDiagramEditor(next);
    setOn(next);
  }, []);
  return [on, change];
}
