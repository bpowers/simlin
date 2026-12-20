// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import type { SceneElement } from '@simlin/engine/scene';

import styles from './Contents.module.css';

const KINDS: Readonly<Record<SceneElement['kind'], string | undefined>> = {
  stock: 'stock',
  flow: 'flow',
  aux: 'variable',
  module: 'module',
  alias: undefined,
  cloud: undefined,
  link: undefined,
  group: 'group',
};

/** What a screen reader is told of a diagram: what is in it, by name and kind, a line for each. */
export function contentsOf(elements: Iterable<SceneElement>): string {
  const named: string[] = [];
  for (const { kind, label } of elements) {
    if (KINDS[kind] !== undefined && label !== null) {
      named.push(`${label.lines.map(({ text }) => text).join(' ')}, ${KINDS[kind]}`);
    }
  }
  return named.join('\n');
}

export const Contents = React.memo(function Contents({ text }: { text: string }): React.ReactElement {
  return (
    <ul className={styles.contents} aria-label="In this diagram">
      {text === '' ? null : text.split('\n').map((name, i) => <li key={i}>{name}</li>)}
    </ul>
  );
});
