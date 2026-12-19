// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * JSON-compatible types for the simlin patch API.
 *
 * These types match the Rust JSON types in src/simlin-formats/src/json.rs
 * and are used for serializing patches to send to the simulation engine.
 */

// Supporting types

/**
 * Scale for graphical function axes.
 */
export interface JsonGraphicalFunctionScale {
  min: number;
  max: number;
}

/**
 * A graphical/table function (lookup table).
 */
export interface JsonGraphicalFunction {
  points?: [number, number][];
  yPoints?: number[];
  kind?: string;
  xScale?: JsonGraphicalFunctionScale;
  yScale?: JsonGraphicalFunctionScale;
}

/**
 * External-data reference (Vensim GET DIRECT DATA / CONSTANTS / LOOKUPS /
 * SUBSCRIPT). Field names and the `kind` string values match the Rust
 * `json::JsonDataSource` serializer in src/simlin-formats/src/json.rs
 * (`#[serde(rename_all = "camelCase")]`; kind is one of
 * `data`/`constants`/`lookups`/`subscript`).
 */
export interface JsonDataSource {
  kind: string;
  file: string;
  tabOrDelimiter: string;
  rowOrCol: string;
  cell: string;
}

/**
 * A conveyor stock. Mirrors the Rust `json::Conveyor` serializer
 * (`#[serde(rename_all = "camelCase")]`); string fields hold XMILE expressions
 * and an absent optional field means the documented default applies.
 */
export interface JsonConveyor {
  transitTime: string;
  capacity?: string;
  inflowLimit?: string;
  sample?: string;
  arrest?: string;
  discrete?: boolean;
  batchIntegrity?: boolean;
  /**
   * Take only the front queue batch per DT. Absent means `false` here (matching
   * the Rust `json::Conveyor` serializer and the protobuf `bool` default). NOTE:
   * the XMILE/spec default for this option is `true`, but that default is
   * applied when *reading XMILE*, not in this serialization layer -- so a
   * hand-authored `.sd.json` that omits `oneAtATime` yields `false`, whereas the
   * same conveyor authored in XMILE with the attribute absent yields `true`.
   */
  oneAtATime?: boolean;
  exponentialLeak?: boolean;
  ignoreEarlierZoneLosses?: boolean;
  /** Options a file gives it that have no meaning in Simlin, each as `name=value`. */
  otherOptions?: string[];
}

/**
 * Marks a flow as a conveyor leakage outflow. Mirrors the Rust `json::Leakage`
 * serializer (`#[serde(rename_all = "camelCase")]`).
 */
export interface JsonLeakage {
  fraction?: string;
  integers?: boolean;
  zoneStart?: string;
  zoneEnd?: string;
}

/**
 * Conveyor inflow-placement method. Mirrors the Rust `json::SpreadFlow`
 * serializer, which is adjacently tagged (`#[serde(tag = "type", content =
 * "distribution")]`): unit variants serialize as `{ type }`, and `dist` carries
 * its distribution equation in `distribution`.
 */
export type JsonSpreadFlow =
  | { type: 'beginning' }
  | { type: 'even' }
  | { type: 'dest' }
  | { type: 'dist'; distribution: string }
  | { type: 'source' };

/**
 * A queue stock: a bare marker with no options (XMILE §4.2), matching the Rust
 * `json::Queue` which serializes to `{}`.
 */
export interface JsonQueue {}

/**
 * Vensim compatibility options for a variable. The conveyor/queue/leakage/
 * spreadflow/overflow fields are XMILE stock/flow options: conveyor and queue
 * ride on stocks, leakage/spreadflow/overflow on flows.
 */
export interface JsonCompat {
  activeInitial?: string;
  nonNegative?: boolean;
  canBeModuleInput?: boolean;
  isPublic?: boolean;
  dataSource?: JsonDataSource;
  conveyor?: JsonConveyor;
  leakage?: JsonLeakage;
  spreadflow?: JsonSpreadFlow;
  queue?: JsonQueue;
  overflow?: boolean;
}

/**
 * An element-specific equation for arrayed variables.
 */
export interface JsonElementEquation {
  subscript: string;
  equation: string;
  compat?: JsonCompat;
  graphicalFunction?: JsonGraphicalFunction;
}

/**
 * Equation structure for arrayed/subscripted variables.
 */
export interface JsonArrayedEquation {
  dimensions: string[];
  equation?: string;
  compat?: JsonCompat;
  elements?: JsonElementEquation[];
  /**
   * Whether `equation` is an EXCEPT default applied to elements not covered
   * by `elements` (Vensim EXCEPT). Matches the Rust `hasExceptDefault` field;
   * only meaningful when a default `equation` is present.
   */
  hasExceptDefault?: boolean;
}

/**
 * A reference mapping between module input/output and parent model variable.
 */
export interface JsonModuleReference {
  src: string;
  dst: string;
}

// Variable types

/**
 * A stock (level, accumulation) variable for JSON serialization.
 */
export interface JsonStock {
  name: string;
  inflows: string[];
  outflows: string[];
  uid?: number;
  initialEquation?: string;
  units?: string;
  documentation?: string;
  arrayedEquation?: JsonArrayedEquation;
  compat?: JsonCompat;
  /** @deprecated Legacy field; read from compat.nonNegative in new format. */
  nonNegative?: boolean;
  /** @deprecated Legacy field; read from compat.canBeModuleInput in new format. */
  canBeModuleInput?: boolean;
  /** @deprecated Legacy field; read from compat.isPublic in new format. */
  isPublic?: boolean;
}

/**
 * A flow (rate) variable for JSON serialization.
 */
export interface JsonFlow {
  name: string;
  uid?: number;
  equation?: string;
  units?: string;
  graphicalFunction?: JsonGraphicalFunction;
  documentation?: string;
  arrayedEquation?: JsonArrayedEquation;
  compat?: JsonCompat;
  /** @deprecated Legacy field; read from compat.nonNegative in new format. */
  nonNegative?: boolean;
  /** @deprecated Legacy field; read from compat.canBeModuleInput in new format. */
  canBeModuleInput?: boolean;
  /** @deprecated Legacy field; read from compat.isPublic in new format. */
  isPublic?: boolean;
}

/**
 * An auxiliary (intermediate calculation) variable for JSON serialization.
 */
export interface JsonAuxiliary {
  name: string;
  uid?: number;
  equation?: string;
  units?: string;
  graphicalFunction?: JsonGraphicalFunction;
  documentation?: string;
  arrayedEquation?: JsonArrayedEquation;
  compat?: JsonCompat;
  /** @deprecated Legacy field; read from compat.canBeModuleInput in new format. */
  canBeModuleInput?: boolean;
  /** @deprecated Legacy field; read from compat.isPublic in new format. */
  isPublic?: boolean;
}

/**
 * A module (submodel) variable for JSON serialization.
 */
export interface JsonModule {
  name: string;
  modelName: string;
  uid?: number;
  units?: string;
  documentation?: string;
  references?: JsonModuleReference[];
  compat?: JsonCompat;
  /** @deprecated Legacy field; read from compat.canBeModuleInput in new format. */
  canBeModuleInput?: boolean;
  /** @deprecated Legacy field; read from compat.isPublic in new format. */
  isPublic?: boolean;
}

/**
 * Union type for all JSON variable types.
 */
export type JsonVariable = JsonStock | JsonFlow | JsonAuxiliary | JsonModule;

// View types

/**
 * A point in a flow's visual representation.
 */
export interface JsonFlowPoint {
  x: number;
  y: number;
  attachedToUid?: number;
}

/**
 * A point in a link's visual representation.
 */
export interface JsonLinkPoint {
  x: number;
  y: number;
}

/**
 * A rectangle for view bounds.
 */
export interface JsonRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * Visual element for a stock.
 */
export interface JsonStockViewElement {
  type: 'stock';
  uid: number;
  name: string;
  x: number;
  y: number;
  labelSide?: string;
}

/**
 * Visual element for a flow.
 */
export interface JsonFlowViewElement {
  type: 'flow';
  uid: number;
  name: string;
  x: number;
  y: number;
  points: JsonFlowPoint[];
  labelSide?: string;
}

/**
 * Visual element for an auxiliary variable.
 */
export interface JsonAuxiliaryViewElement {
  type: 'aux';
  uid: number;
  name: string;
  x: number;
  y: number;
  labelSide?: string;
}

/**
 * Visual element for a cloud (source/sink).
 */
export interface JsonCloudViewElement {
  type: 'cloud';
  uid: number;
  flowUid: number;
  x: number;
  y: number;
}

/**
 * Visual element for a causal link.
 */
export interface JsonLinkViewElement {
  type: 'link';
  uid: number;
  fromUid: number;
  toUid: number;
  arc?: number;
  multiPoints?: JsonLinkPoint[];
  polarity?: string;
}

/**
 * Visual element for a module.
 */
export interface JsonModuleViewElement {
  type: 'module';
  uid: number;
  name: string;
  x: number;
  y: number;
  labelSide?: string;
}

/**
 * Visual element for an alias (ghost).
 */
export interface JsonAliasViewElement {
  type: 'alias';
  uid: number;
  aliasOfUid: number;
  x: number;
  y: number;
  labelSide?: string;
}

/**
 * Visual element for a group/sector.
 */
export interface JsonGroupViewElement {
  type: 'group';
  uid: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * Union type for view elements.
 */
export type JsonViewElement =
  | JsonStockViewElement
  | JsonFlowViewElement
  | JsonAuxiliaryViewElement
  | JsonCloudViewElement
  | JsonLinkViewElement
  | JsonModuleViewElement
  | JsonAliasViewElement
  | JsonGroupViewElement;

/**
 * A view/diagram in the model.
 */
export interface JsonView {
  elements: JsonViewElement[];
  kind?: string;
  viewBox?: JsonRect;
  /** Zoom factor (1.0 = 100%); omitted means 1.0. */
  zoom?: number;
  useLetteredPolarity?: boolean;
}

// Simulation specs

/**
 * Simulation specification.
 */
export interface JsonSimSpecs {
  startTime: number;
  endTime: number;
  dt?: string;
  saveStep?: number;
  method?: string;
  timeUnits?: string;
}

// Project structure types

/**
 * A dimension for subscripted variables.
 */
export interface JsonDimension {
  name: string;
  elements?: string[];
  size?: number;
  mapsTo?: string;
}

/**
 * A unit definition.
 */
export interface JsonUnit {
  name: string;
  equation?: string;
  disabled?: boolean;
  aliases?: string[];
}

/**
 * Metadata for a feedback loop.
 */
export interface JsonLoopMetadata {
  uids: number[];
  name: string;
  deleted?: boolean;
  description?: string;
}

/**
 * Marks a model as a callable macro template and records its calling convention.
 */
export interface JsonMacroSpec {
  parameters: string[];
  primaryOutput: string;
  additionalOutputs?: string[];
}

/**
 * Semantic/organizational group for categorizing model variables.
 * This is distinct from visual diagram groups (JsonGroupViewElement).
 */
export interface JsonModelGroup {
  name: string;
  doc?: string;
  parent?: string;
  members: string[];
  runEnabled?: boolean;
}

/**
 * Source information for imported projects.
 */
export interface JsonSource {
  extension?: 'xmile' | 'vensim';
  content?: string;
}

/**
 * A model in the project.
 */
export interface JsonModel {
  name: string;
  stocks: JsonStock[];
  flows: JsonFlow[];
  auxiliaries: JsonAuxiliary[];
  modules?: JsonModule[];
  simSpecs?: JsonSimSpecs;
  views?: JsonView[];
  loopMetadata?: JsonLoopMetadata[];
  groups?: JsonModelGroup[];
  macroSpec?: JsonMacroSpec;
}

/**
 * A complete system dynamics project.
 */
export interface JsonProject {
  name: string;
  simSpecs: JsonSimSpecs;
  models: JsonModel[];
  dimensions?: JsonDimension[];
  units?: JsonUnit[];
  source?: JsonSource;
}

// Patch operation payloads

/**
 * Payload for upsert stock operation.
 */
export interface UpsertStockPayload {
  stock: JsonStock;
}

/**
 * Payload for upsert flow operation.
 */
export interface UpsertFlowPayload {
  flow: JsonFlow;
}

/**
 * Payload for upsert auxiliary operation.
 */
export interface UpsertAuxPayload {
  aux: JsonAuxiliary;
}

/**
 * Payload for upsert module operation.
 */
export interface UpsertModulePayload {
  module: JsonModule;
}

/**
 * Payload for delete variable operation.
 */
export interface DeleteVariablePayload {
  ident: string;
}

/**
 * Payload for rename variable operation.
 */
export interface RenameVariablePayload {
  from: string;
  to: string;
}

/**
 * Payload for upsert view operation.
 */
export interface UpsertViewPayload {
  index: number;
  view: JsonView;
}

/**
 * Payload for delete view operation.
 */
export interface DeleteViewPayload {
  index: number;
}

/**
 * Payload for update stock flows operation.
 * Updates only the inflows/outflows of an existing stock, preserving all other fields.
 */
export interface UpdateStockFlowsPayload {
  ident: string;
  inflows: string[];
  outflows: string[];
}

/**
 * Payload for set equation operation: a scalar's equation (a stock's initial
 * value), or the equation every element of an arrayed variable follows.
 * Everything else about the variable -- its dimensions, its elements' own
 * equations -- stays as it is.
 */
export interface SetEquationPayload {
  ident: string;
  equation: string;
}

/**
 * Payload for set units operation; an empty string clears the units.
 */
export interface SetUnitsPayload {
  ident: string;
  units: string;
}

/**
 * Payload for set notes operation: the variable's documentation; an empty
 * string clears it.
 */
export interface SetNotesPayload {
  ident: string;
  notes: string;
}

/**
 * Payload for set lookup operation: the variable's lookup table; `null` removes
 * it. Its equation, and any lookups its elements have of their own, stay.
 */
export interface SetLookupPayload {
  ident: string;
  lookup: JsonGraphicalFunction | null;
}

/**
 * Payload for set sim specs operation.
 */
export interface SetSimSpecsPayload {
  simSpecs: JsonSimSpecs;
}

// Operation types with type discriminator

export interface UpsertStockOp {
  type: 'upsertStock';
  payload: UpsertStockPayload;
}

export interface UpsertFlowOp {
  type: 'upsertFlow';
  payload: UpsertFlowPayload;
}

export interface UpsertAuxOp {
  type: 'upsertAux';
  payload: UpsertAuxPayload;
}

export interface UpsertModuleOp {
  type: 'upsertModule';
  payload: UpsertModulePayload;
}

export interface DeleteVariableOp {
  type: 'deleteVariable';
  payload: DeleteVariablePayload;
}

export interface RenameVariableOp {
  type: 'renameVariable';
  payload: RenameVariablePayload;
}

/**
 * Changes some elements of a view, by uid, and takes others out of it. The
 * model follows: a variable is renamed, made or deleted with its element, and a
 * stock's flows are those attached to it.
 */
export interface EditViewOp {
  type: 'editView';
  payload: { index: number; upsert: JsonViewElement[]; remove: number[] };
}

export interface UpsertViewOp {
  type: 'upsertView';
  payload: UpsertViewPayload;
}

export interface DeleteViewOp {
  type: 'deleteView';
  payload: DeleteViewPayload;
}

export interface SetSimSpecsOp {
  type: 'setSimSpecs';
  payload: SetSimSpecsPayload;
}

/**
 * Payload for adding a new model to the project.
 */
export interface AddModelPayload {
  name: string;
}

/**
 * Add a new model to the project.
 * Matches the Rust JsonProjectOperation::AddModel variant in libsimlin/src/patch.rs.
 */
export interface AddModelOp {
  type: 'addModel';
  payload: AddModelPayload;
}

export interface UpdateStockFlowsOp {
  type: 'updateStockFlows';
  payload: UpdateStockFlowsPayload;
}

export interface SetEquationOp {
  type: 'setEquation';
  payload: SetEquationPayload;
}

export interface SetUnitsOp {
  type: 'setUnits';
  payload: SetUnitsPayload;
}

export interface SetNotesOp {
  type: 'setNotes';
  payload: SetNotesPayload;
}

export interface SetLookupOp {
  type: 'setLookup';
  payload: SetLookupPayload;
}

/**
 * Union type for model operations.
 */
export type JsonModelOperation =
  | UpsertStockOp
  | UpsertFlowOp
  | UpsertAuxOp
  | UpsertModuleOp
  | DeleteVariableOp
  | RenameVariableOp
  | UpsertViewOp
  | EditViewOp
  | DeleteViewOp
  | UpdateStockFlowsOp
  | SetEquationOp
  | SetUnitsOp
  | SetNotesOp
  | SetLookupOp;

/**
 * Union type for project operations.
 */
export type JsonProjectOperation = SetSimSpecsOp | AddModelOp;

// Patch structures

/**
 * A patch containing operations for a specific model.
 */
export interface JsonModelPatch {
  name: string;
  ops: JsonModelOperation[];
}

/**
 * A patch containing project-level and model-level operations.
 */
export interface JsonProjectPatch {
  projectOps?: JsonProjectOperation[];
  models?: JsonModelPatch[];
}

// Type guards for discriminating operations

export function isUpsertStock(op: JsonModelOperation): op is UpsertStockOp {
  return op.type === 'upsertStock';
}

export function isUpsertFlow(op: JsonModelOperation): op is UpsertFlowOp {
  return op.type === 'upsertFlow';
}

export function isUpsertAux(op: JsonModelOperation): op is UpsertAuxOp {
  return op.type === 'upsertAux';
}

export function isUpsertModule(op: JsonModelOperation): op is UpsertModuleOp {
  return op.type === 'upsertModule';
}

export function isDeleteVariable(op: JsonModelOperation): op is DeleteVariableOp {
  return op.type === 'deleteVariable';
}

export function isRenameVariable(op: JsonModelOperation): op is RenameVariableOp {
  return op.type === 'renameVariable';
}

export function isUpsertView(op: JsonModelOperation): op is UpsertViewOp {
  return op.type === 'upsertView';
}

export function isDeleteView(op: JsonModelOperation): op is DeleteViewOp {
  return op.type === 'deleteView';
}

export function isUpdateStockFlows(op: JsonModelOperation): op is UpdateStockFlowsOp {
  return op.type === 'updateStockFlows';
}

// Type guards for project operations

export function isSetSimSpecs(op: JsonProjectOperation): op is SetSimSpecsOp {
  return op.type === 'setSimSpecs';
}

export function isAddModel(op: JsonProjectOperation): op is AddModelOp {
  return op.type === 'addModel';
}
