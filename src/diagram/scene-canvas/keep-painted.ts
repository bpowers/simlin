// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { LABEL_FONTS, LABEL_WEIGHTS } from './theme';

/**
 * Has what is painted on a canvas painted `again` whenever that has to be done
 * though nothing of it has changed, until what is returned is called. `box`
 * holds the canvas, and has a colour of the theme with a transition on it.
 */
export function keepPainted(box: HTMLElement, surface: HTMLCanvasElement, again: () => void): () => void {
  // Painted colours do not follow the theme; the box's own does, and is heard.
  box.addEventListener('transitionrun', again);
  // A label painted before its font arrived is in another. Not every browser
  // tells of a font that only a canvas uses (WebKit does not), so it is asked for.
  document.fonts?.addEventListener('loadingdone', again);
  for (const weight of LABEL_WEIGHTS) {
    document.fonts?.load(`${weight} 12px ${LABEL_FONTS}`).then(again, () => {});
  }
  // A browser can take back what was painted, from a page that is not seen or
  // when the graphics card starts over.
  surface.addEventListener('contextrestored', again);
  document.addEventListener('visibilitychange', again);
  // The box is as large as it was on a screen that is finer or coarser.
  let screen: MediaQueryList | undefined;
  const anotherScreen = (): void => {
    screen?.removeEventListener('change', anotherScreen);
    screen = window.matchMedia?.(`(resolution: ${window.devicePixelRatio}dppx)`);
    screen?.addEventListener('change', anotherScreen);
    again();
  };
  anotherScreen();
  return () => {
    box.removeEventListener('transitionrun', again);
    document.fonts?.removeEventListener('loadingdone', again);
    surface.removeEventListener('contextrestored', again);
    document.removeEventListener('visibilitychange', again);
    screen?.removeEventListener('change', anotherScreen);
  };
}
