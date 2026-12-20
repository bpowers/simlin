// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// This enum MUST mirror libsimlin's `SimlinErrorCode` (the C ABI wire
// format in src/libsimlin/src/lib.rs) value-for-value: error codes reach
// TypeScript as raw integers from that enum, NOT from the engine's internal
// `ErrorCode` (which numbers some variants differently). Engine codes that
// libsimlin collapses (e.g. the `Todo*` family) arrive as `Generic`.
// An identical copy lives in src/core/errors.ts (core never imports this
// package's index), held to this one by src/core/tests/errors.test.ts. This enum
// and `SimlinErrorCode` in src/engine/src/internal/types.ts are both held to
// the codes libsimlin names by tests/integration.test.ts.
export enum ErrorCode {
  NoError = 0,
  DoesNotExist = 1,
  XmlDeserialization = 2,
  VensimConversion = 3,
  ProtobufDecode = 4,
  UnrecognizedEof = 6,
  UnrecognizedToken = 7,
  ExtraToken = 8,
  UnclosedComment = 9,
  UnclosedQuotedIdent = 10,
  ExpectedNumber = 11,
  UnknownBuiltin = 12,
  BadBuiltinArgs = 13,
  EmptyEquation = 14,
  BadModuleInputDst = 15,
  NotSimulatable = 17,
  BadTable = 18,
  BadSimSpecs = 19,
  CircularDependency = 21,
  BadDimensionName = 24,
  BadModelName = 25,
  MismatchedDimensions = 26,
  DuplicateVariable = 28,
  UnknownDependency = 29,
  VariablesHaveErrors = 30,
  UnitDefinitionErrors = 31,
  Generic = 32,
  UnitMismatch = 33,
  BadOverride = 34,
  NoAppInUnits = 35,
  ExpectedInteger = 41,
  DuplicateUnit = 43,
  Interrupted = 46,
  RunStopped = 47,
}

export function errorCodeDescription(code: ErrorCode): string {
  switch (code) {
    case ErrorCode.NoError:
      return 'Internal error';
    case ErrorCode.DoesNotExist:
      return 'Does not exist';
    case ErrorCode.XmlDeserialization:
      return 'XML deserialization error';
    case ErrorCode.VensimConversion:
      return 'Vensim conversion error';
    case ErrorCode.ProtobufDecode:
      return 'Internal error (protocol buffer decoding)';
    case ErrorCode.UnrecognizedEof:
      return 'Unexpectedly reached the end of the equation';
    case ErrorCode.UnrecognizedToken:
      return 'Unrecognized input in equation';
    case ErrorCode.ExtraToken:
      return 'Extra input after equation fully parsed';
    case ErrorCode.UnclosedComment:
      return 'Unclosed comment';
    case ErrorCode.UnclosedQuotedIdent:
      return 'Unclosed quoted identifier';
    case ErrorCode.ExpectedNumber:
      return 'Expected a literal number';
    case ErrorCode.UnknownBuiltin:
      return 'Reference to unknown or unimplemented builtin';
    case ErrorCode.BadBuiltinArgs:
      return 'Incorrect arguments to a builtin function (e.g. too many, too few)';
    case ErrorCode.EmptyEquation:
      return 'Variable has empty equation';
    case ErrorCode.BadModuleInputDst:
      return 'Module input destination is unknown';
    case ErrorCode.NotSimulatable:
      return 'Model has errors and is not simulatable';
    case ErrorCode.BadTable:
      return 'No graphical function for specified variable';
    case ErrorCode.BadSimSpecs:
      return 'Simulation Specs are not valid';
    case ErrorCode.CircularDependency:
      return 'Circular dependency';
    case ErrorCode.BadDimensionName:
      return 'Unknown dimension name';
    case ErrorCode.BadModelName:
      return 'Unknown model name';
    case ErrorCode.MismatchedDimensions:
      return 'Mismatched dimensions';
    case ErrorCode.DuplicateVariable:
      return 'Duplicate variable';
    case ErrorCode.UnknownDependency:
      return 'Equation refers to unknown variable';
    case ErrorCode.VariablesHaveErrors:
      return 'Variables have equation errors';
    case ErrorCode.UnitDefinitionErrors:
      return "The project's unit definitions have errors";
    case ErrorCode.Generic:
      return 'Generic error from core engine';
    case ErrorCode.UnitMismatch:
      return 'Unit mismatch';
    case ErrorCode.BadOverride:
      return 'Invalid value override';
    case ErrorCode.NoAppInUnits:
      return 'Function calls are not allowed in unit definition';
    case ErrorCode.ExpectedInteger:
      return 'Expected an integer';
    case ErrorCode.DuplicateUnit:
      return 'Duplicate unit definition';
    case ErrorCode.Interrupted:
      return 'Stopped for other work on the project; try again';
    case ErrorCode.RunStopped:
      return 'The run stopped before its end';
  }
  return 'Unknown error from core engine';
}
