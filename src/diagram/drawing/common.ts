// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { Node, Descendant } from 'slate';

import { CustomText, CustomElement } from './SlateEditor';

export function plainDeserialize(type: 'label' | 'equation', str: string): CustomElement[] {
  return str.split('\n').map((line: string): CustomElement => {
    const text: CustomText = { text: line };
    return {
      type,
      children: [text],
    };
  });
}

export function plainSerialize(value: Descendant[]): string {
  return value.map((n) => Node.string(n)).join('\n');
}

export interface Point {
  x: number;
  y: number;
}

export interface Circle extends Point {
  r: number;
}

export interface Rect {
  top: number;
  left: number;
  right: number;
  bottom: number;
}

export interface Box {
  readonly width: number;
  readonly height: number;
}

export function mergeBounds(a: Rect, b: Rect): Rect {
  return {
    top: Math.min(a.top, b.top),
    left: Math.min(a.left, b.left),
    right: Math.max(a.right, b.right),
    bottom: Math.max(a.bottom, b.bottom),
  };
}

export function calcViewBox(elements: readonly (Rect | undefined)[]): Rect | undefined {
  if (elements.length === 0) {
    return undefined;
  }

  const initial = {
    top: Infinity,
    left: Infinity,
    right: -Infinity,
    bottom: -Infinity,
  };

  const bounds: Rect = elements.reduce<Rect>((view, box) => {
    if (box === undefined) {
      return view;
    }
    return mergeBounds(view, box);
  }, initial);

  return bounds;
}

// A stored name without the quotes around the whole of it: how the name has to
// be spelled, and not part of what it is called. A name quoted in parts is left
// as it is. storedName puts the quotes back when a name needs them.
const withoutQuotes = (name: string): string => {
  return /^"((?:\\"|[^"])*)"$/.exec(name)?.[1] ?? name;
};

// The text of a label for a stored name; `display_name` in
// src/simlin-diagram/src/common.rs is the same rule.
export const displayName = (name: string): string => {
  return withoutQuotes(name).replace(/\\n/g, '\n').replace(/_/g, ' ');
};

// Normalize a user-entered label before committing it as a variable name:
// trim each line, drop blank lines (leading, trailing, or interior), and keep
// intentional interior line breaks. An all-whitespace input collapses to ''
// -- callers treat an empty result as a cancelled edit rather than committing
// a nameless variable.
export const sanitizeLabelInput = (raw: string): string => {
  return raw
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .join('\n');
};

// Encode a display-form name for storage: variable names persist line breaks
// as a literal backslash-n (displayName above decodes them). Every newline is
// encoded -- a single-occurrence replace here once produced idents containing
// raw newlines for multi-line names.
export const encodeNameNewlines = (name: string): string => {
  return name.replace(/\n/g, '\\n');
};

// The spelling a name typed into a label is stored under: line breaks encoded,
// and a name with a period in quotes. The engine reads a period outside quotes
// as what separates a module from its variable, so a variable stored under such
// a name cannot be read by any equation and stops the whole model from running.
export const storedName = (typed: string): string => {
  const name = encodeNameNewlines(typed);
  return name.includes('.') && !name.includes('"') ? `"${name}"` : name;
};

// Convert a display name to a single-line searchable format.
// Handles both actual newlines (from XMILE parsing) and escaped newlines (from edits).
export const searchableName = (name: string): string => {
  return withoutQuotes(name).replace(/\\n|\n/g, ' ');
};

// FIXME: this is sort of gross, but works.  The main use is to check
// the result
export const isInf = (n: number): boolean => {
  return !isFinite(n) || Math.abs(n) > 2e14;
};

export const isZero = (n: number, tolerance = 0.0000001): boolean => {
  return Math.abs(n) < tolerance;
};

export const isEqual = (a: number, b: number, tolerance = 0.0000001): boolean => {
  return isZero(a - b, tolerance);
};

export const square = (n: number): number => {
  return Math.pow(n, 2);
};

export const distance = (a: Point, b: Point): number => {
  const dx = a.x - b.x;
  const dy = a.y - b.y;
  return Math.sqrt(square(dx) + square(dy));
};

import { AuxRadius, StockWidth, StockHeight, ModuleWidth, ModuleHeight } from './default';

/**
 * Returns the half-width and half-height used to position a label
 * relative to an element's center. Each element type has its own
 * visual bounds: stocks and modules are rectangles with distinct
 * dimensions; everything else (aux, flow) uses the aux circle radius.
 */
export function labelRadii(elementType: string): { rw: number; rh: number } {
  switch (elementType) {
    case 'stock':
      return { rw: StockWidth / 2, rh: StockHeight / 2 };
    case 'module':
      return { rw: ModuleWidth / 2, rh: ModuleHeight / 2 };
    default:
      return { rw: AuxRadius, rh: AuxRadius };
  }
}

export function screenToCanvasPoint(x: number, y: number, zoom: number): Point {
  const canvas = new DOMPoint(x, y).matrixTransform(
    new DOMMatrix([
      zoom,
      0,
      0,
      zoom,
      0, // dx
      0, // dy
    ]).inverse(),
  );

  return {
    x: canvas.x,
    y: canvas.y,
  };
}
