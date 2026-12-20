// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import type { SceneLabel } from '@simlin/engine/scene';

import { LABEL_FONTS } from './theme';

import styles from './SceneCanvas.module.css';

/** Room around the text, in the diagram's units. */
const PADDING = 5;
const LINE_HEIGHT = 14;
const CHARACTER_WIDTH = 6;

export interface NameEditorProps {
  /** The label the name is written in, and where its first line is on the canvas. */
  readonly label: SceneLabel;
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
  readonly text: string;
  /** Why the name was refused. */
  readonly error: string | undefined;
  readonly onType: (text: string) => void;
  readonly onDone: () => void;
  readonly onCancel: () => void;
  /** Something else took the keyboard. */
  readonly onLeave: () => void;
}

/** A field laid over an element's label, with all of its name selected. */
export function NameEditor(props: NameEditorProps): React.ReactElement {
  const { label, x, y, zoom, text, error } = props;
  const field = React.useRef<HTMLTextAreaElement>(null);
  const errorId = React.useId();

  React.useEffect(() => {
    field.current?.focus({ preventScroll: true });
    field.current?.select();
  }, []);

  const lines = text.split('\n');
  const width = (Math.max(...lines.map((line) => line.length)) * CHARACTER_WIDTH + 2 * PADDING) * zoom;

  // As tall as its lines, those it is wrapped into as well: letters are wider
  // than the field allows for in some scripts.
  React.useLayoutEffect(() => {
    const { style } = field.current!;
    style.height = '0';
    style.height = `${Math.max(field.current!.scrollHeight, lines.length * LINE_HEIGHT * zoom)}px`;
  }, [text, width, zoom]);

  const left = { start: x - PADDING * zoom, middle: x - width / 2, end: x - width + PADDING * zoom }[label.anchor];

  const handleKeyDown = (e: React.KeyboardEvent): void => {
    // Keys that go to an input method, which 229 stands for where the browser
    // ends the composition first.
    if (e.nativeEvent.isComposing || e.keyCode === 229) {
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      props.onDone();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      props.onCancel();
    }
  };

  return (
    <div className={styles.name} style={{ left, top: y - label.fontSize * zoom, width }}>
      <textarea
        ref={field}
        aria-label="Name"
        aria-invalid={error !== undefined || undefined}
        aria-describedby={error === undefined ? undefined : errorId}
        autoCapitalize="off"
        autoComplete="off"
        spellCheck={false}
        value={text}
        style={{
          fontFamily: LABEL_FONTS,
          fontSize: label.fontSize * zoom,
          lineHeight: `${LINE_HEIGHT * zoom}px`,
          textAlign: ({ start: 'left', middle: 'center', end: 'right' } as const)[label.anchor],
        }}
        onChange={(e) => props.onType(e.target.value)}
        onKeyDown={handleKeyDown}
        onBlur={(e) => {
          // When it is the window that lost the keyboard, this is still where it
          // comes back to.
          if (document.activeElement !== e.target) {
            props.onLeave();
          }
        }}
      />
      {error !== undefined && (
        <div id={errorId} className={styles.nameError} role="alert">
          {error}
        </div>
      )}
    </div>
  );
}
