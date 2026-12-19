// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// The engine package owns the rule, and this names its one copy: a second one
// disagrees exactly where the rule is not trivial, and then a variable has one
// name here and another in the engine. The module is pure and imports nothing,
// so using it loads none of the engine.
export { canonicalizeIdent as canonicalize } from '@simlin/engine/internal/canonicalize';
