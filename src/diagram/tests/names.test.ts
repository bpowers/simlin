// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect } from '@rstest/core';

import { sanitizeLabelInput, searchableName, storedName } from '../names';

describe('names', () => {
  describe('storedName', () => {
    const cases: ReadonlyArray<[typed: string, stored: string]> = [
      ['New Students', 'New Students'],
      ['two\nlines', 'two\\nlines'],
      ['Rate 2.0', '"Rate 2.0"'],
      ['Rate\n2.0', '"Rate\\n2.0"'],
      ['"Rate 2.0"', '"Rate 2.0"'],
      ['5" pipe v1.0', '5" pipe v1.0'],
    ];
    for (const [typed, stored] of cases) {
      it(`${JSON.stringify(typed)} is stored as ${JSON.stringify(stored)}`, () => {
        expect(storedName(typed)).toBe(stored);
      });
    }
  });

  describe('searchableName', () => {
    const cases: ReadonlyArray<[stored: string, searched: string]> = [
      ['simple name', 'simple name'],
      ['', ''],
      // Files bring line breaks as such, and edits spell them.
      ['maximum\ngrowth rate', 'maximum growth rate'],
      ['maximum\\ngrowth rate', 'maximum growth rate'],
      ['fraction\nof carrying\\ncapacity used', 'fraction of carrying capacity used'],
      // Quotes around the whole of a name are how it is spelled.
      ['"Goal 1.5 for Temperature"', 'Goal 1.5 for Temperature'],
      ['"two\\nlines 1.5"', 'two lines 1.5'],
      ['"say \\"x\\" 1.5"', 'say \\"x\\" 1.5'],
      ['"a.b"."c.d"', '"a.b"."c.d"'],
      ['5" pipe', '5" pipe'],
      ['"open', '"open'],
      ['"', '"'],
    ];
    for (const [stored, searched] of cases) {
      it(`${JSON.stringify(stored)} is searched for as ${JSON.stringify(searched)}`, () => {
        expect(searchableName(stored)).toBe(searched);
      });
    }
  });

  describe('sanitizeLabelInput', () => {
    it('trims surrounding whitespace on a single-line name', () => {
      expect(sanitizeLabelInput('  births  ')).toBe('births');
    });

    it('drops a trailing newline left by an accidental line break', () => {
      expect(sanitizeLabelInput('drain\n')).toBe('drain');
    });

    it('drops leading and interior blank lines but keeps intentional breaks', () => {
      expect(sanitizeLabelInput('\nfraction of\n\n  carrying capacity  \n')).toBe('fraction of\ncarrying capacity');
    });

    it('collapses all-whitespace input to the empty string (treated as cancel)', () => {
      expect(sanitizeLabelInput('  \n \n\t')).toBe('');
      expect(sanitizeLabelInput('')).toBe('');
    });
  });
});
