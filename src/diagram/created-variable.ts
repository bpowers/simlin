// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core

import {
  auxFromJson,
  flowFromJson,
  moduleFromJson,
  stockFromJson,
  type NamedViewElement,
  type Variable,
} from '@simlin/core/datamodel';

/**
 * The variable the engine makes for an element that is new to a model, which
 * the rendered model holds until the engine has made it.
 */
export function createdVariable({ type, name }: NamedViewElement): Variable {
  switch (type) {
    case 'stock':
      return stockFromJson({ name, inflows: [], outflows: [], initialEquation: '' });
    case 'flow':
      return flowFromJson({ name, equation: '' });
    case 'module':
      return moduleFromJson({ name, modelName: '', references: [] });
    case 'aux':
      return auxFromJson({ name, equation: '' });
  }
}
