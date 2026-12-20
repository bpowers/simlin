// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** What names on a diagram are written in: Roboto, and where the page has none, what `.canvas text` falls back to. */
export const LABEL_FONTS = "'Roboto', 'Open Sans', 'Arial', sans-serif";
/** How heavy the names of variables, and of groups, are written (`docs/design/diagram-scene.md`). */
export const LABEL_WEIGHTS: readonly number[] = [300, 500];

/** The colours of a diagram, by what they are for. */
export interface DiagramTheme {
  readonly black: string;
  readonly white: string;
  readonly cloud: string;
  readonly connector: string;
  readonly field: string;
  readonly textLight: string;
  readonly textMuted: string;
  readonly selected: string;
  readonly targetGood: string;
  readonly targetBad: string;
  readonly warning: string;
  readonly selectionBox: string;
}

const TOKENS: Readonly<Record<keyof DiagramTheme, string>> = {
  black: '--color-black',
  white: '--color-white',
  cloud: '--color-cloud-stroke',
  connector: '--color-connector',
  field: '--color-field-bg',
  textLight: '--color-text-light',
  textMuted: '--color-text-muted',
  selected: '--color-selected',
  targetGood: '--color-target-good',
  targetBad: '--color-target-bad',
  warning: '--color-indicator-warning',
  selectionBox: '--color-drag-selection',
};

/** The theme an element is in: the tokens of `theme.css` as they apply to it. */
export function themeOf(element: Element): DiagramTheme {
  const style = window.getComputedStyle(element);
  return Object.fromEntries(
    Object.entries(TOKENS).map(([name, token]) => [name, style.getPropertyValue(token).trim()]),
  ) as unknown as DiagramTheme;
}
