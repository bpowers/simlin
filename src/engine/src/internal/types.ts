// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Type definitions matching simlin.h

// Pointer types - all are numbers in JavaScript but aliases help documentation
export type Ptr = number;
export type SimlinProjectPtr = number;
export type SimlinModelPtr = number;
export type SimlinSimPtr = number;
export type SimlinErrorPtr = number;
export type SimlinLoopsPtr = number;
export type SimlinLinksPtr = number;
export type SimlinErrorDetailPtr = number;

// Error codes for the C API
export enum SimlinErrorCode {
  NoError = 0,
  DoesNotExist = 1,
  XmlDeserialization = 2,
  VensimConversion = 3,
  ProtobufDecode = 4,
  InvalidToken = 5,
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
  BadModuleInputSrc = 16,
  NotSimulatable = 17,
  BadTable = 18,
  BadSimSpecs = 19,
  NoAbsoluteReferences = 20,
  CircularDependency = 21,
  ArraysNotImplemented = 22,
  MultiDimensionalArraysNotImplemented = 23,
  BadDimensionName = 24,
  BadModelName = 25,
  MismatchedDimensions = 26,
  ArrayReferenceNeedsExplicitSubscripts = 27,
  DuplicateVariable = 28,
  UnknownDependency = 29,
  VariablesHaveErrors = 30,
  UnitDefinitionErrors = 31,
  Generic = 32,
  UnitMismatch = 33,
  BadOverride = 34,
  NoAppInUnits = 35,
  NoSubscriptInUnits = 36,
  NoIfInUnits = 37,
  NoUnaryOpInUnits = 38,
  BadBinaryOpInUnits = 39,
  NoConstInUnits = 40,
  ExpectedInteger = 41,
  ExpectedIntegerOne = 42,
  DuplicateUnit = 43,
  ExpectedModule = 44,
  ExpectedIdent = 45,
  Interrupted = 46,
  RunStopped = 47,
}

// Error kind categorizing where in the project the error originates
export enum SimlinErrorKind {
  Project = 0,
  Model = 1,
  Variable = 2,
  Units = 3,
  Simulation = 4,
}

// Unit error kind for distinguishing types of unit-related errors
export enum SimlinUnitErrorKind {
  NotApplicable = 0,
  Definition = 1,
  Consistency = 2,
  Inference = 3,
}

// Severity of an error detail. Error = the model cannot simulate or a value is
// wrong; Warning = an advisory (e.g. a unit mismatch) that
// does not make the model invalid.
export enum SimlinErrorSeverity {
  Error = 0,
  Warning = 1,
}

// For a detail about a subscript that runs off a dimension, which end it runs
// off - matches SimlinReadPast in simlin.h.
export enum SimlinReadPast {
  None = 0,
  BeforeFirst = 1,
  AfterLast = 2,
}

// JSON format specifier
export enum SimlinJsonFormat {
  Native = 0,
  Sdai = 1,
}

// Link polarity
export enum SimlinLinkPolarity {
  Positive = 0,
  Negative = 1,
  Unknown = 2,
}

// Loop polarity - matches SimlinLoopPolarity in simlin.h. MostlyReinforcing/
// MostlyBalancing ("Rux"/"Bux") are of a loop that showed both signs in a run
// (GH #495).
export enum SimlinLoopPolarity {
  Reinforcing = 0,
  Balancing = 1,
  Undetermined = 2,
  MostlyReinforcing = 3,
  MostlyBalancing = 4,
}

// Error detail structure - matches SimlinErrorDetail in simlin.h
export interface ErrorDetail {
  code: SimlinErrorCode;
  message: string | null;
  modelName: string | null;
  variableName: string | null;
  startOffset: number;
  endOffset: number;
  kind: SimlinErrorKind;
  unitErrorKind: SimlinUnitErrorKind;
  severity: SimlinErrorSeverity;
  // The bare human-readable reason without the source snippet or the
  // model/variable summary line that `message` carries (e.g. "the equation
  // computes to units 'people', but the variable's specified units are
  // 'person'"). Null when the error has no
  // separate reason string.
  details: string | null;
  // The element of an arrayed variable the error is about, as its canonical
  // key ("young", "nyc,young"), or null when it is about the variable as a
  // whole. When the element has an equation of its own, startOffset and
  // endOffset index that equation's text.
  elementName: string | null;
  // For a subscript that runs off a dimension, the dimension's canonical name
  // and which end; null and None for every other detail.
  readPastDimension: string | null;
  readPast: SimlinReadPast;
  // For a reference whose dimensions disagree with its reader's, the
  // variable read (canonical) and the dimensions of it the reader has no
  // element of (canonical, comma-separated; null when the reference
  // subscripts the variable past its dimensions); null for every other
  // detail.
  mismatchedReadVariable: string | null;
  mismatchedReadDimensions: string | null;
}

// Link structure - matches SimlinLink in simlin.h
export interface Link {
  from: string;
  to: string;
  polarity: SimlinLinkPolarity;
  score: Float64Array | null;
  // Relative link score (GH #652): the raw score normalized per target into
  // [-1, 1], comparable between one target's inputs. Non-null exactly when
  // score is.
  relativeScore: Float64Array | null;
  // How many of the links to this link's `to` target ever acted (GH #998); 0
  // where there is no run. A group of ONE reads exactly +/-1 by construction.
  scoredInputCount: number;
}

// The links of a SimlinLinks, and which steps their scores are of: the first
// and every so many after it.
export interface Links {
  links: Link[];
  scoredEvery: number;
}

// Loop structure - matches SimlinLoop in simlin.h
export interface Loop {
  id: string;
  variables: string[];
  polarity: SimlinLoopPolarity;
  // Modeler-assigned loop name (via SetLoopName), or null when the loop has no
  // assigned name.
  name: string | null;
  // Polarity-confidence ratio in [0, 1] behind `polarity` (GH #495): 1 for a
  // clean reinforcing/balancing loop, 0 for undetermined; the structural loop
  // surface is 1/0 by design.
  polarityConfidence: number;
  // Result-scoped cycle-partition index (GH #685), or null for a loop with no
  // parent-level partition. Indices are dense, first-appearance order; not
  // stable across edits -- key on the partition stock set for durable identity.
  partition: number | null;
  // Its score at each saved step and its share of what went on in its partition;
  // null for a loop of a model that was not run, and for one that has no score.
  score: Float64Array | null;
  relativeScore: Float64Array | null;
  // How many loops it is, and those of an array's elements by themselves.
  loopCount: number;
  elements: Loop[];
  // Why it has no score in any run ("passes a leak"), or null for one that has.
  notScored: string | null;
}

// The loops of a SimlinLoops, and what it says of them.
export interface Loops {
  loops: Loop[];
  complete: boolean;
  // How many there would be with none left out, or null where nobody counted.
  total: number | null;
  scoredEvery: number;
  note: string | null;
}
