// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { lineColour, resultsIn, warningAt, WARNING_RADIUS, type Marks, type Size, type View } from './paint';
import type { Picture } from './picture';

const mark = (name: 'path' | 'circle', attributes: Readonly<Record<string, string | number>>): SVGElement => {
  const element = document.createElementNS('http://www.w3.org/2000/svg', name);
  Object.entries(attributes).forEach(([attribute, value]) => element.setAttribute(attribute, `${value}`));
  return element;
};

/**
 * Puts what a window shows of a diagram in `place` as the engine's own picture
 * of it (`svg`), which takes the shape of any paper and is as fine as the
 * printer, where what was painted for the screen would be stretched. The
 * engine's picture has no results and no warnings: they are laid over it.
 */
export function drawForPaper(
  place: HTMLElement,
  svg: string,
  picture: Picture,
  view: View,
  size: Size,
  marks: Pick<Marks, 'series' | 'hasWarning'>,
): void {
  place.innerHTML = svg;
  const drawn = place.querySelector('svg')!;
  drawn.removeAttribute('style');
  drawn.setAttribute('viewBox', [-view.x, -view.y, size.width / view.zoom, size.height / view.zoom].join(' '));
  drawn.setAttribute('preserveAspectRatio', 'xMidYMin');
  for (const element of picture.elements()) {
    const results = resultsIn(element, marks);
    if (results !== undefined) {
      const { x, y, width, axis, lines } = results;
      const line = (d: string, stroke: string, strokeWidth: number): SVGElement =>
        mark('path', { d, stroke, 'stroke-width': strokeWidth, 'stroke-linecap': 'round', fill: 'none' });
      drawn.append(line(`M${x},${y + axis}h${width}`, 'rgba(0, 0, 0, 0.4)', 0.75));
      lines.forEach((points, i) => {
        const at: string[] = [];
        for (let k = 0; k < points.length; k += 2) {
          at.push(`${x + points[k]},${y + points[k + 1]}`);
        }
        drawn.append(line(`M${at.join('L')}`, lineColour(i, lines.length), 0.5));
      });
    }
    const warning = marks.hasWarning(element) ? warningAt(element) : undefined;
    if (warning !== undefined) {
      const dot = mark('circle', { cx: warning.x, cy: warning.y, r: WARNING_RADIUS });
      dot.style.fill = 'var(--color-indicator-warning)';
      drawn.append(dot);
    }
  }
}
