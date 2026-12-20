// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect } from '@rstest/core';

import { MODEL_FILE_EXTENSIONS, isModelFileExtension, modelFileExtension } from '../model-file';

describe('the kind of a model file', () => {
  it('is the extension of its name, however that is spelled', () => {
    for (const extension of MODEL_FILE_EXTENSIONS) {
      expect(modelFileExtension(`model.${extension}`)).toBe(extension);
      expect(modelFileExtension(`A model, v1.2.${extension.toUpperCase()}`)).toBe(extension);
    }
  });

  it('is XMILE for a name that says nothing', () => {
    for (const name of ['model', 'model.xml', 'mdl', 'model.mdl.txt', 'model.', '']) {
      expect(modelFileExtension(name)).toBe('xmile');
    }
  });

  it('is told from what is none', () => {
    for (const value of ['MDL', 'xml', '', undefined, null, 1, ['mdl']]) {
      expect(isModelFileExtension(value)).toBe(false);
    }
  });
});
