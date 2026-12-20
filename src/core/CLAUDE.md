# @simlin/core

Shared data models and common utilities used by both frontend and backend TypeScript packages.

For global development standards, see the root [CLAUDE.md](/CLAUDE.md).
For build/test/lint commands, see [docs/dev/commands.md](/docs/dev/commands.md).

## Key Files

- `datamodel.ts` -- Protobuf-based core data structures: `Project`, `Model`, `Variable`, `Equation`, `Dimension`, `UnitMap`
- `canonicalize.ts` -- The engine's name rule under core's name: a re-export of `@simlin/engine`'s `canonicalizeIdent`, the one copy in TypeScript.
  Never write a second one here: names read by another rule find no results, errors or edits for exactly the variables whose names are unusual.
  It is the one runtime import core has from the engine package, a module that imports nothing
- `common.ts` -- Common types and utilities
- `collections.ts` -- Collection utility functions
- `errors.ts` -- `ErrorCode` and `errorCodeDescription`: a copy of `@simlin/engine`'s table (core never imports that package's index, which loads the engine), held to that table by `tests/errors.test.ts`
- `model-file.ts` -- The kinds of file a project is imported from, by their extension, for the app that sends one, the server that keeps it and the editor that saves into it
- `index.ts` -- Public exports

## Contracts

- Variables carry BOTH `ident` (canonical; the `Model.variables` Map key, and it must match engine-canonical idents in sim results, error details, and view-element lookups) and an optional `rawName` (the display spelling from the wire `name`, e.g. "Total Students").
  `*FromJson` populates `rawName`; `*ToJson` emits `rawName ?? ident` as `name`.
  A view element's name is put right as the view is read when, as stored, it names no variable but another spelling of it does (`elementName`, the one place that mends projects already stored: one imported from Vensim can lack the quotes a name with a period needs).
  This is what keeps the editor's full-upsert paths from downgrading an imported model's display names one edit at a time (issue #906): the engine stores the payload's `name` verbatim and does all matching canonically (issue #890), so the payload's spelling is authoritative for presentation.
- `Stock`, `Flow`, and `Aux` interfaces all carry `canBeModuleInput` and `isPublic` boolean fields.
  These are read from `compat` in JSON deserialization and written back to `compat` when true.
  The fields control which variables appear as module input/output ports in the diagram editor.
- The full engine `compat` field set round-trips through `datamodel.ts`: `activeInitial`, `nonNegative`, `canBeModuleInput`, `isPublic`, `dataSource`, plus the conveyor/queue markers -- `conveyor`/`queue` on `Stock`, `leakage`/`spreadflow`/`overflow` on `Flow`.
  This is load-bearing: the editor re-serializes a variable as a FULL upsert on any edit (`Editor.tsx` via `stockToJson`/`flowToJson`/`auxToJson`), so any compat field the conversion drops is silently stripped from the model the moment an unrelated field is edited.
  `Aux` and `Module` deliberately omit the conveyor markers (the engine's uniform Compat accepts them there, but no importer or editor produces them on those kinds).
- Sim results attach to variables as `data` through `groupSeriesByIdent(data, previous?)` (series grouped per variable ident; a variable whose Series objects are unchanged keeps `previous`'s array) and `projectAttachSeries(project, grouped, modelName)` (attaches those arrays by identity).
  A host that re-renders the project often must attach a stable grouping: the diagram's sparklines memoize on the array's identity.
- `Model.macroSpec?: MacroSpec` (`parameters`/`primaryOutput`/`additionalOutputs`) is set exactly when the model is a callable macro template (imported `:MACRO:` / XMILE `<macro>`).
  `macroSpecFromJson`/`macroSpecToJson` round-trip it; `additionalOutputs` is omitted from JSON when empty.
  Consumers gate macro-marked models out of module-reference UI (`@simlin/diagram`'s `isMacroModel`).

## Tests

- `tests/datamodel.test.ts` -- Data model tests (includes round-trip serialization for `canBeModuleInput`/`isPublic` and the conveyor/queue compat markers)
- `tests/datamodel-roundtrip-e2e.test.ts` -- Drives the REAL WASM engine serializer to pin the editor's full-upsert fidelity contract (skips when the engine build is absent)
- `tests/diagram-names-e2e.test.ts` -- Every diagram element of every model under `test/` names a variable, read through the real engine (skips when the engine build is absent)
- `tests/errors.test.ts` -- The error-code table against `@simlin/engine`'s: same codes, same descriptions
