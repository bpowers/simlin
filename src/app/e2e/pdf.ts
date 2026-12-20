// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { inflateSync } from 'node:zlib';

export interface Rectangle {
  /** As it is on the paper, in points. */
  readonly width: number;
  readonly height: number;
  /** How many times as wide as high it was drawn, before anything stretched it. */
  readonly sides: number;
}

/** The rectangles drawn on the pages of a PDF that Chromium printed. */
export function rectanglesOn(pdf: Buffer): Rectangle[] {
  const found: Rectangle[] = [];
  for (let at = pdf.indexOf('stream\n'); at !== -1; at = pdf.indexOf('stream\n', at + 1)) {
    let text: string;
    try {
      text = inflateSync(pdf.subarray(at + 7)).toString('latin1');
    } catch {
      // The word is in `endstream` too, and in what is not compressed.
      continue;
    }
    // How long what is one unit across and one unit down comes out.
    const outer: Array<[number, number]> = [];
    let scale: [number, number] = [1, 1];
    const numbers: number[] = [];
    for (const token of text.split(/\s+/)) {
      const [a, , , d] = numbers.slice(-6);
      const [, , width, height] = numbers.slice(-4);
      if (token === 'q') {
        outer.push(scale);
      } else if (token === 'Q') {
        scale = outer.pop() ?? [1, 1];
      } else if (token === 'cm') {
        scale = [scale[0] * a, scale[1] * d];
      } else if (token === 're' && height !== undefined) {
        const [across, down] = scale;
        found.push({ width: Math.abs(width * across), height: Math.abs(height * down), sides: width / height });
      }
      if (/^-?[\d.]+$/.test(token)) {
        numbers.push(Number(token));
      } else {
        numbers.length = 0;
      }
    }
  }
  return found;
}
