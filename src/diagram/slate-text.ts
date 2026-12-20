// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { Node, type BaseEditor, type Descendant } from 'slate';
import type { ReactEditor } from 'slate-react';
import type { HistoryEditor } from 'slate-history';

export type CustomEditor = BaseEditor & ReactEditor & HistoryEditor;

export type CustomElement = {
  type: 'equation';
  children: CustomText[];
};

export type FormattedText = { text: string; error?: true; warning?: true };

export type CustomText = FormattedText;

declare module 'slate' {
  interface CustomTypes {
    Editor: CustomEditor;
    Element: CustomElement;
    Text: CustomText;
  }
}

/** Text as the elements of a Slate editor, one for each line. */
export function plainDeserialize(type: CustomElement['type'], text: string): CustomElement[] {
  return text.split('\n').map((line) => ({ type, children: [{ text: line }] }));
}

export function plainSerialize(value: Descendant[]): string {
  return value.map((element) => Node.string(element)).join('\n');
}
