# Tech Debt Tracker

Known debt items consolidated from CLAUDE.md files and codebase analysis.
Each entry has a description, component, severity, and measurement command.

## Items

### 2. `unwrap_or_default()` Usage in the Rust Crates

- **Component**: simlin-formats, simlin-tools, simlin-compiler
- **Severity**: medium
- **Description**: `unwrap_or_default()` can mask unexpected conditions by silently substituting default values.
  Many uses are idiomatic (e.g. `map.get().unwrap_or_default()` for missing keys), but others should be replaced with explicit error handling or `Option`/`Result` propagation.
  Tracked as a measurement, not enforced by ratchet -- automated grep-based enforcement cannot distinguish idiomatic from problematic uses and incentivizes worse code.
- **Measure**: `rg 'unwrap_or_default\(\)' --type rust -g '!*tests*' -g '!*proptest*' -c src/simlin-*/src`
- **Count**: 208, of which simlin-formats 125 (as of 2026-12-19)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 6. `@simlin/core` -> `@simlin/engine` Dependency Direction

- **Component**: core, engine
- **Severity**: low
- **Description**: `@simlin/core` depends on `@simlin/engine`.
  This means the "shared data models" package depends on the WASM engine wrapper.
  Evaluate whether to invert this relationship or restructure so core is truly a leaf package.
- **Measure**: Check `src/core/package.json` dependencies
- **Owner**: unassigned
- **Last reviewed**: 2026-02-15

### 7. `.unwrap()` in the Rust Crates

- **Component**: simlin-formats, simlin-edit
- **Severity**: medium
- **Description**: Most calls are in tests, some of them in modules beside the code.
  A number is in production code paths, where a failure would be better told as an error.
- **Measure**: `rg '\.unwrap\(\)' --type rust -g '!*tests*' -g '!*proptest*' -c src/simlin-*/src` (which counts test modules inside a source file)
- **Count**: 1,142, of which simlin-formats 784 and simlin-edit 184 (as of 2026-12-19)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 8. `.unwrap()` in libsimlin

- **Component**: libsimlin
- **Severity**: medium
- **Description**: `.unwrap()` calls in the C interface, most of them of a lock that a panic has poisoned.
  Panicking across an FFI boundary ends the host's process.
  Those that can fail should be converted to return error codes through the FFI error mechanism.
- **Measure**: `rg '\.unwrap\(\)' --type rust src/libsimlin/src/ -g '!*tests*' -c`
- **Count**: 87 occurrences across 12 files (as of 2026-12-19)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 9. Explicit `any` Types in TypeScript

- **Component**: TypeScript packages (diagram, server, app, core)
- **Severity**: medium
- **Description**: 42 explicit `: any` type annotations and 24 `as any` type assertions across the TypeScript codebase.
  Heaviest concentrations: Editor.tsx (14 `: any`), server/authn.ts (7 `: any`), server/models/table-firestore.ts (5 `: any`), Canvas.tsx (5 `as any`), VariableDetails.tsx (4 `as any`).
  These bypass type safety and should be replaced with proper types.
- **Measure**: `rg ': any\b' --glob '*.{ts,tsx}' src/ -c` and `rg 'as any\b' --glob '*.{ts,tsx}' src/ -c`
- **Count**: 42 `: any` + 24 `as any` = 66 total (as of 2026-02-15)
- **Owner**: unassigned
- **Last reviewed**: 2026-02-15

### 10. `console.log/warn/error` in Production TypeScript

- **Component**: TypeScript packages (diagram, app, engine, server)
- **Severity**: low
- **Description**: 50 `console.*` calls in production TypeScript code (non-test).
  Breakdown: diagram (37 across 8 files, mostly VariableDetails.tsx with 19), app (5), engine (4), server (4).
  These should be replaced with structured logging or removed.
- **Measure**: `rg 'console\.(log|warn|error)\(' --glob '*.{ts,tsx}' src/diagram/ src/app/ src/engine/src/ src/server/ -c`
- **Count**: 50 occurrences across 18 files (as of 2026-02-15)
- **Owner**: unassigned
- **Last reviewed**: 2026-02-15

### 11. TODO/FIXME Comments

- **Component**: all
- **Severity**: low
- **Description**: 24 TODO/FIXME/HACK/XXX comments across the codebase (Rust and TypeScript).
  These represent acknowledged but unresolved work items that should be triaged into tracked issues or resolved.
- **Measure**: `rg 'TODO|FIXME|HACK|XXX' --glob '*.{rs,ts,tsx}' src/ -c`
- **Count**: 24 occurrences across 15 files (as of 2026-12-19)
- **Owner**: unassigned
- **Last reviewed**: 2026-02-15

### 12. `#[allow(dead_code)]` Suppressions

- **Component**: simlin-formats
- **Severity**: low
- **Description**: VDF record decoders (`vdf/record_results.rs`) and a few importer helpers carry `#[allow(dead_code)]`.
- **Measure**: `rg '#\[allow\(dead_code\)\]' --type rust src/simlin-*/src -c`
- **Count**: 10, of which simlin-formats 7 (as of 2026-12-19)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 14. TypeScript Test Coverage Gaps

- **Component**: app, core, server, engine, diagram
- **Severity**: medium
- **Description**: Large portions of TypeScript code lack corresponding test files.
  The app package has zero tests.
  The core package has 1 test file (datamodel.test.ts).
  The server package has 7 test files but no coverage for database models, auth helpers, route handlers, or rendering pipeline.
  The engine package has 8 test files covering the public API but no unit tests for internal modules (dispose, memory, import-export, error handling).
  The diagram package has 24 test files but none for the 23 component library files (Paper, Tabs, Card, etc.) or major UI modules (VariableDetails, ModelPropertiesDrawer, HostedWebEditor).
- **Measure**: `find src/{app,core,diagram,engine,server} -name '*.test.ts' -o -name '*.test.tsx' | grep -v node_modules | wc -l`
- **Count**: 40 test files total: diagram (24), engine (8), server (7), core (1), app (0) (as of 2026-02-15)
- **Owner**: unassigned
- **Last reviewed**: 2026-02-15

### 16. `eprintln!` in Library Code

- **Component**: simlin-formats
- **Severity**: low
- **Description**: The MDL reader prints a warning where the mode of a `GET DATA BETWEEN TIMES` is no constant and it takes interpolation for it (`mdl/xmile_compat.rs`).
  It should be one of the import's own warnings, which a host shows.
- **Measure**: `rg 'eprintln!' --type rust src/simlin-*/src src/libsimlin/src -g '!*tests*'`
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 19. Rust VDF Parser Boundary Parity

- **Component**: simlin-engine (src/simlin-formats/src/vdf.rs)
- **Severity**: RESOLVED (2026-07-05)
- **Description**: (**Resolved** on branch `vdf-parity-fixes`.) `tools/vdf_xray.py` handled several VDF boundary cases the Rust parser had not adopted.
  The two decode rules were ported to Rust `extract_data`: (1) per-block bitmap width -- `VdfFile::parse` now reads header `0x7C` (block time-point grid count) alongside `0x78` (saved count), and `VdfFile::block_bitmap_layout` discriminates each block by "u16 count == bitmap popcount" (preferring the compact saved-grid width when both match), with full-grid blocks decoded over the whole grid and sampled at the saved Time positions (`block_positions_for_time_values`, origin from the last saved time) -- fixing the garbage decode of the class-0x05 input blocks on the saved-suffix `risk.vdf`/`risk2.vdf` fixtures; (2) raw-zero OT entries with dynamic class `0x11` and a nonzero section-6 final value now decode as all-NaN missing data (`inline_ot_entry_is_missing`; 455 such slots on `Ref.vdf`) instead of constant 0.0, and the C-LEARN comparator skips such reference-missing columns (`vdf_reference_is_missing` in `src/simlin-tests/tests/integration/simulate.rs`).
  The other two boundary cases the entry listed were already moot in Rust: the slot table and section-6 arrays are decoded from exact header/section-header pointers (`slot_table_from_header`, header `0x58`/`0x5C`/`0x60`), so the `SCEN01.VDF` candidate-scan preference and the empty-ref-stream overrun do not arise.
  Covered by `test_saved_suffix_blocks_use_wider_bitmap_grid`, `test_ref_raw_zero_dynamic_ot_entries_decode_as_missing`, and the `risk.vdf`/`risk2.vdf` extension of `test_section6_final_values_match_extracted_last_values`.

### 29. LTM LOOPSCORE / PATHSCORE Builtins Not Implemented

- **Component**: simlin-compiler
- **Severity**: low
- **Description**: The reference treats `LOOPSCORE(path...)` and `PATHSCORE(path...)` as equation-level primitives.
  Simlin does not implement either as a builtin, but the *capability* LOOPSCORE exists for -- naming a loop and scoring it every run regardless of what is ranked above it -- is implemented as pinned loops (`SetLoopName` patch primitive -> `LoopMetadata`).
  What is missing is the equation-level syntax: a modeler cannot write `LOOPSCORE(a, b, c)` inside another variable's equation and use the value.
- **Tracked in**: #484 (LTM tracking epic: #488)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-19

### 33. VDF 0x53 Result-Family Tail Is Undecoded

- **Component**: VDF tooling / simlin-engine
- **Severity**: medium
- **Description**: Local `third_party/uib_sd/zambaqui` files with magic `7f f7 17 53` parse like ordinary eight-section simulation-result VDFs for the primary run, but header word `0x68` points past the normal sparse-block run into an additional sensitivity/optimization-style payload.
  `tools/vdf_xray.py` can now inspect the ordinary run structures, but the extra tail and production Rust support for this result-family container are not decoded.
- **Owner**: unassigned
- **Last reviewed**: 2026-04-24

### 36. darwin-x64 Not Included in the @simlin/mcp npm Distribution

- **Component**: simlin-mcp (`.github/workflows/mcp-release.yml`)
- **Severity**: low
- **Description**: The npm release workflow for `@simlin/mcp` does not produce a macOS Intel (darwin-x64) binary.
  The only macOS target it builds is `darwin-arm64` (Apple Silicon).
  Intel Mac users cannot install the package via npm optionalDependencies.
  The fix is to add a `cargo-zigbuild --target x86_64-apple-darwin` step to the release workflow and a `"@simlin/mcp-darwin-x64"` entry to the `package.json` optionalDependencies.
- **Owner**: unassigned
- **Last reviewed**: 2026-04-25

### 39. Web deploy uploads the whole monorepo and GAE installs the full dep set

- **Component**: deploy (`scripts/deploy-web.sh`, `app.yaml`, `.gcloudignore`, `src/server/package.json`)
- **Severity**: medium
- **Description**: `pnpm deploy:web` runs `gcloud app deploy` from the repo root, which uploads the entire workspace (minus `.gcloudignore`).
  On the App Engine instance, GAE's Node buildpack runs `pnpm install` against the root `package.json` + `pnpm-workspace.yaml`, which installs dependencies for **every** workspace package -- including `@rsbuild/*`, `slate`, `radix-ui`, rspress, and so on.
  None of this is needed at runtime: the server's actual prod-dep closure is ~10 third-party packages plus `@simlin/core` and `@simlin/engine`.
  The `NODE_ENV=production` env var that should skip devDependencies is broken under pnpm v10 (upstream bug [GoogleCloudPlatform/buildpacks#591](https://github.com/GoogleCloudPlatform/buildpacks/issues/591), still open as of 2026-05-08).
- **Symptom**: GAE deploy is slow and the instance image is fat.
  `.npmrc`'s `strict-peer-dependencies=true` makes any unmet transitive peer in the unrelated workspace packages abort the whole deploy.
  A new devDep added to e.g. `src/diagram` for purely local tooling can break production deploys.
- **Status (2026-06-27): implemented as `pnpm deploy:web:staged`, locally proven, pending a real `gcloud --no-promote` test before it replaces `deploy:web`.** The staged path (`scripts/deploy-web-staged.sh` -> `scripts/build-deploy-staging.mjs` + the pure transforms in `scripts/deploy-staging-manifests.mjs`) assembles a self-contained `deploy-staging/` whose `package.json` is exactly the server's prod closure, and deploys `gcloud app deploy deploy-staging/app.yaml`.
  The workspace-ref blocker is resolved by vendoring `@simlin/core` and `@simlin/engine` into `deploy-staging/vendor/` and rewriting them (and core's transitive `@simlin/engine` ref) to `file:` deps; a `pnpm-lock.yaml` is generated for the minimal manifest.
  Confirmed the buildpack lever from Google's docs: App Engine standard ALWAYS reinstalls from the deployed `package.json` + lockfile and has no vendored-`node_modules` escape hatch, so the only thing that shrinks the install is the deployed manifest.
  Note the pnpm10 devDep bug is a side issue -- the dominant bloat is installing the *whole workspace* (app/diagram/website prod deps: React, slate, radix, rspress), which a `--prod` install at the root would still pull.
- **Locally verified (2026-06-27)**: builder runs; an isolated `pnpm install --frozen-lockfile --prod` OUTSIDE the repo (no workspace/`.npmrc` ancestor, the GAE-faithful case) succeeds from the generated lockfile; the full server-side `libsimlin.wasm` (with `simlin_project_render_png`) materializes at the `__dirname` path; `node lib/index.js` boots ("WASM module initialized"), serves `/`->200, `/api/user`->401, `/static/js/sd-component.js`->200, `/robots.txt`->200.
  Result: **590 MB / 1171 pkgs -> 80 MB / 230 pkgs** (~86% smaller), 28.7 MB upload payload.
  Unit tests in `scripts/tests/deploy-staging-manifests.test.mjs`.
- **Remaining before retiring `deploy:web`**: a real `gcloud app deploy --no-promote` against a staging GAE version to confirm the nodejs24 buildpack honors `packageManager: pnpm@10.6.0` (corepack) and accepts the frozen `lockfileVersion`.
  Until then `deploy:web` stays as the proven fallback.
  This also incidentally fixes #695 (the staged upload is ~clean, well under the 10k file cap) and narrows #40 (only repo `public/` is still transiently mutated by the reused `deploy:assemble`).
- **Owner**: unassigned

### 40. Web deploy mutates tracked public/

- **Component**: deploy (`src/app/package.json` `deploy:assemble` / `deploy:clean`, `scripts/deploy-web.sh`, `public/`)
- **Severity**: low
- **Description**: The deploy step copies the rsbuild output (`src/app/build/*`, `src/app/build-component/static/...`) directly into the tracked `public/` directory and removes the tracked symlinks (`src/app/public`, `src/server/public`, `src/server/default_projects`) so `gcloud` doesn't traverse the same content twice.
  The cleanup step (`deploy:clean`) restores them with `git checkout HEAD --` and `rm -rf public/asset-manifest.json public/static/{js,wasm,css,media}`.
  This works -- a bash `trap` in `scripts/deploy-web.sh` now guarantees the cleanup runs even on Ctrl-C/error -- but it's structurally fragile: any new build output category that lands under `public/static/` needs to be added to the `rm -rf` list (we missed `static/css` and `static/media` until 2026-05-08), and a partial-cleanup recovery still requires a manual `git checkout`.
- **Why it's not fixed yet**: The clean fix overlaps with item 39 (staging-dir deploy): assemble the SPA into `<dir>/public/` rather than the workspace `public/`, and `gcloud app deploy` from `<dir>`.
  With nothing written into the tracked tree, no cleanup is needed -- `<dir>` is just removed when done.
  Same blockers as 39.
- **Mitigation in place**: `scripts/verify-deploy-build.sh` and a `git status --porcelain`-must-be-empty check in CI's `frontend` job catch the "missed a path in deploy:clean" regression class on every PR.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 41. POST /api/projects/:u/:p is not transactional

- **Component**: server (`src/server/api.ts`, the save handler)
- **Severity**: low
- **Description**: The handler writes the File before the version-conditional `project.update`, because the `Table` interface has no cross-table transaction.
  A stale version fails fast before anything is written, the loser of a version race (409) and a transport failure (500) delete the File they wrote (`cleanupUnreferencedFile`), and the preview is invalidated only after a successful update.
  Two windows remain: a crash between the two writes leaks one File, and a winner saving byte-identical content in the same millisecond (same file id) that commits between the cleanup's re-read and its delete could lose its File.
- **Suspected fix**: Move file create + project update into a single Firestore transaction, which needs a transaction primitive on the `Table` interface.
- **Owner**: unassigned
- **Last reviewed**: 2026-10-11

### 42. Username and project-name validation absent; Firestore filterId is single-replace

- **Component**: server (`src/server/api.ts:309-370`, `src/server/models/table-firestore.ts:38-40`)
- **Severity**: medium
- **Description**: There is no allowlist regex on usernames or project names at the API layer.
  A username containing `/` registers fine, but Firestore then rejects subsequent `${userId}/${projectSlug}` writes as INVALID_ARGUMENT, bricking the account.
  `FirestoreTable.filterId` uses `id.replace('/', '|')` (single replace), so an id with multiple `/` is partially escaped, and a username containing a literal `|` could collide with the escaped form of another user's id.
  Pre-existing.
- **Suspected fix**: Apply an allowlist regex such as `/^[a-z0-9][a-z0-9-]{0,38}$/` to usernames (and a similar one to project names) at the API boundary; switch `filterId` to `replaceAll('/', '|')`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 43. Private-project name enumeration via response-shape asymmetry

- **Component**: server (`src/server/route-handlers.ts:50-73`)
- **Severity**: medium
- **Description**: `createProjectRouteHandler` returns 404 for projects that don't exist, but 302 (redirect to `/`) for private projects that the requester doesn't own.
  The two responses are trivially distinguishable by an unauthenticated client, allowing enumeration of private project names belonging to a known username.
  Mild risk for an SD-modeling tool but a real information leak.
  Introduced in commit d44d3aea (`#210`).
- **Suspected fix**: Standardise on the same response (e.g. always 404) for "doesn't exist" and "exists privately, not yours".
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 44. populateExamples uses an async predicate in Array.filter

- **Component**: server (`src/server/new-user.ts:58-67`)
- **Severity**: medium
- **Description**: `files.filter(async (file) => { ... return stats.isDirectory(); })` returns a Promise from every callback, and Promises are always truthy, so `filter` is a no-op: every directory entry (including non-directories) flows into the subsequent `populateExample` loop.
  The bug is masked today only because each `populateExample` call is wrapped in try/catch and logs failures silently.
  Pre-existing.
- **Suspected fix**: `for await` accumulating into a new array, or `await Promise.all(files.map(...))` followed by a synchronous `.filter`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 45. temp-<uuid> user creation race produces unrecoverable duplicates

- **Component**: server (`src/server/authn.ts:128-176`)
- **Severity**: medium
- **Description**: The first-sign-in path is check-then-insert: `findOneByScan({email})` -> if no user, create `temp-<uuidV4()>`.
  Two simultaneous first sign-ins for the same email both insert distinct `temp-` rows, after which every subsequent `findOneByScan({email})` throws `expected single result document, not 2`.
  The recovery branch only handles the temp+real case (deletes temps when a real user exists); two-temps never converge.
  Pre-existing.
- **Suspected fix**: Wrap the check-and-insert in a Firestore transaction that re-reads the email index, or hash the email to a deterministic temp ID so concurrent inserts collide on the primary key.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 46. interceptWriteHeaders patched res.writeHead returns undefined

- **Component**: server (`src/server/headers.ts:9-37`)
- **Severity**: low
- **Description**: The replacement `res.writeHead` is an arrow function that ends with `return this as ServerResponse;`.
  In strict CJS module scope `this` is `undefined`, so the patched method returns `undefined` instead of the `Response`.
  The only current caller (`request-logger.ts:42`) uses `res.writeHead(500)` and discards the return value, so the bug is latent -- but any future caller that chains `res.writeHead(...).end(...)` or relies on the documented `ServerResponse` return type will crash silently.
  Pre-existing.
- **Suspected fix**: Convert the arrow to a regular function (so `this` binds to the response) or capture `res` in the closure and `return res;` explicitly.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 47. POST /api/projects/:u/:p loosely validates currVersion

- **Component**: server (`src/server/api.ts:254-265`)
- **Severity**: low
- **Description**: `if (!req.body.currVersion)` is falsy for `0` (unreachable today since versions start at 1) but truthy for `-1`.
  The `as number` cast is type-only, with no runtime conversion: a client sending `currVersion: "1"` produces `newVersion = projectVersion + 1 = "11"` (string concat), and the new version is stored as a string.
  Pre-existing.
- **Suspected fix**: Replace with `Number.isInteger(req.body.currVersion) && req.body.currVersion > 0` (or a parsed-then-validated `Number(...)` step) before using the value.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 48. ?project= redirect input validation absent

- **Component**: app (`src/app/App.tsx:228-231`)
- **Severity**: medium
- **Description**: `urlParams.get('project')` is passed directly to `<Redirect to={projectParam}>` with no shape validation.
  Same-origin browser policy prevents cross-origin redirects, but a value like `?project=//evil.com/page` (or `?project=/foo/../bar`) is a valid same-origin pushState path that fools the subsequent `/\/.*\/.*/` path-shape check at `App.tsx:235` and routes the user to a confusing or attacker-controlled path.
  Introduced in commit 48a1e10a (`#107`).
- **Suspected fix**: Validate against an allowlist before redirecting, e.g. `if (projectParam && /^\/[^/][^/]*\/[^/]+$/.test(projectParam))`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 49. env.js dotenv block is permanently dead code

- **Component**: app (`src/app/config/env.js:25-35`)
- **Severity**: low
- **Description**: `require('dotenv-expand')(require('dotenv').config(...))` always throws `MODULE_NOT_FOUND` because neither package is installed.
  The catch swallows it silently, and the comment misleadingly suggests the loading is conditional rather than universally broken.
  Result: any `.env*` files in `src/app/` are ignored.
  Introduced in commit d0bc3e37 (`#214`).
- **Suspected fix**: Add `dotenv` and `dotenv-expand` to `src/app/package.json` if `.env` loading is actually wanted, or delete the block (and the `dotenv` export from `paths.js`) if not.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 50. paths.js still carries CRA leftovers

- **Component**: app (`src/app/config/paths.js:16-90`)
- **Severity**: low
- **Description**: A large fraction of `paths.js` predates the rsbuild migration and is no longer consumed: `getPublicUrlOrPath`, `publicUrlOrPath`, the `homepage` lookup, `appPublic`, `yarnLockFile`, `appNodeModules`, `appPackageJson`, `appTsConfig`, `moduleFileExtensions`, and `resolveModule`.
  The actually-used exports are `appPath`, `appBuild`, `componentBuild`, `appHtml`, `appIndexJs`, `componentIndexJs`, and (conditionally) `dotenv`.
  Introduced in commit d0bc3e37 (`#214`).
- **Suspected fix**: Trim the file to the consumed exports; delete the helpers that backed the dead exports.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 51. Dev-server proxy whitelist references non-existent endpoints

- **Component**: app (`src/app/config/rsbuild/shared.config.js:96-110`)
- **Severity**: low
- **Description**: The dev-server proxy matches paths starting with `/api/`, `/auth/`, `/oauth/`, `/logout`, `/render/`, `/session`, and `/download/`, but only `/api/*` and `/session` actually exist on the backend (see `src/server/app.ts:252,260`, `src/server/authn.ts:234,238`).
  The dead matchers are noise; worse, several use `startsWith` and so prefix-collide: `/sessionAlpha` would be proxied even though only `/session` is a real route.
  Introduced in commit 9c7403e6 (rsbuild migration).
- **Suspected fix**: Reduce the matcher to the actual endpoints; switch `/session` from `startsWith` to equality (`pathname === '/session'`).
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 52. NewProject and NewUser submit handlers have no double-click guard

- **Component**: app (`src/app/NewProject.tsx:132-140`, `src/app/NewUser.tsx:90-98`)
- **Severity**: medium
- **Description**: Both `handleClose` methods schedule the create-project / create-user POST via `setTimeout` without any in-flight guard.
  A second click before the first POST resolves enqueues a duplicate request.
  The server does not enforce uniqueness, so the user can wind up with duplicate projects (or trigger a 409 cascade) on a slow network.
  Pre-existing.
- **Suspected fix**: Add a `submitting` boolean to component state, set it on the first click, disable the submit button while it is true, and reset it in the request's success/error handler.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 53. InnerApp constructor side effects fire twice under StrictMode; auth listener leaks

- **Component**: app (`src/app/App.tsx:97-115`)
- **Severity**: low
- **Description**: `connectAuthEmulator`, `onAuthStateChanged`, and the initial `setTimeout(this.getUserInfo)` all run in the `InnerApp` constructor.
  Under React 18+ StrictMode in dev these double-fire, and the unsubscribe handle returned by `onAuthStateChanged` is discarded so the listener leaks on unmount.
  In production `InnerApp` is the root component and never unmounts, so the leak is cosmetic; the dev double-fire is the more visible symptom.
  The pattern predates the React 18->19 upgrade and was ratified by commit 846c69eb (`#162`) without revisiting it.
- **Suspected fix**: Move the side effects into `componentDidMount`; store the `onAuthStateChanged` unsubscribe handle and call it from `componentWillUnmount`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 54. printUrls strips /index with substring replace instead of an anchored regex

- **Component**: app (`src/app/config/rsbuild/shared.config.js:91-93`)
- **Severity**: low
- **Description**: `url.replace('/index', '')` strips the first occurrence of `/index` anywhere in the URL.
  A URL like `http://localhost:3000/index/foo/index` would become `http://localhost:3000/foo/index`, and any project path containing the literal substring `/index` (e.g. a hypothetical `username/index-models`) would have it stripped from the printed URL.
  Introduced in commit 9c7403e6 (rsbuild migration).
- **Suspected fix**: `url.replace(/\/index$/, '')` so only a trailing `/index` is removed.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 55. Stale rsbuild-migration leftovers in src/app

- **Component**: app (`src/app/build-comparison-results.json`, `src/app/config/build-utils.js:28`)
- **Severity**: low
- **Description**: Two artifacts of the rsbuild migration are still present and harmless but misleading: (a) `build-comparison-results.json` is a one-shot rsbuild-vs-webpack size comparison snapshot from the migration, no longer consumed by anything; (b) `canReadAsset` in `build-utils.js` still excludes `service-worker.js` from the asset-readability check, but no service worker exists in the project.
  Introduced in commit 9c7403e6 (rsbuild migration) / d0bc3e37 (`#214`).
- **Suspected fix**: Delete both.
  If a service worker is reintroduced later, the exclusion can come back with it.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 58. TS Dimension type loses parent/mappings/size/mapsTo from JSON round-trip

- **Component**: core (`src/core/datamodel.ts:1336-1356`)
- **Severity**: low
- **Description**: The TS `Dimension` interface only carries `name` and `subscripts`, while the Rust JSON `Dimension` has `size`, `mapsTo`, `mappings`, and `parent`.
  Today the deployed save paths bypass the TS `Project` for serialisation so the loss is invisible -- but `projectAttachData()` consults `dim.subscripts` to splay arrayed-variable Series data, and for indexed subdimensions the engine emits empty `elements`.
  So TS sees an empty `subscripts` array and silently fails to attach data for any variable arrayed over an indexed subdimension; the user would observe missing sparkline series.
  Pre-existing.
- **Suspected fix**: Extend the TS `Dimension` type with `parent`/`mappings` (and optionally `size`) and use them in `projectAttachData`; alternatively add a code comment documenting the limitation and the safe paths if a full fix is out of scope.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 59. disposeProject mutates projectChildren during for-of iteration

- **Component**: engine (`src/engine/src/worker-server.ts:454-473`)
- **Severity**: low
- **Description**: `disposeProject` iterates `for (const childHandle of children)` while `disposeModel` / `disposeSim` (called from inside the loop) mutate the same `Set` via `this.projectChildren` bookkeeping.
  ECMAScript's `Set` iterator handles deletion of the *current* element well, so the code happens to work today, but a future change that deletes a not-yet-visited entry would silently skip handles and leak resources.
  The post-loop `this.projectChildren.delete(workerHandle)` is also redundant once iteration finishes.
  Introduced in commit 1b516b63 (`#238`).
- **Suspected fix**: Snapshot the set with `[...children]` before iterating; remove the redundant post-loop `delete`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 60. No CI feature matrix for the engine crates' lib-only configurations

- **Component**: build / CI (`scripts/pre-commit`, `.github/workflows/`, the `Cargo.toml` of each engine crate)
- **Severity**: low (was medium; the dev-target half of this is now structurally impossible — see below)
- **Description**: Neither the pre-commit hook nor CI exercises a Cargo **feature matrix** for the engine crates, so feature-gating bugs in a **library** are invisible to the canonical gate.
  The features: simlin-formats `schema` (default), `file_io`, `ext_data`; simlin-diagram `png_render`; simlin-edit `schema`, `invariants`; simlin-engine `ai_info` (default); simlin-layout `layout_eval`; simlin-tools `schema` (default); and each one's `test-support`.

  **Historical failure (no longer reachable).** During Phase 7c of the Vensim macro epic a subagent added `src/simlin-engine/tests/metasd_macros.rs` (which calls the `file_io`-gated `load_dat`/`load_csv`) WITHOUT the mirroring `required-features = ["file_io"]` entry.
  That broke `cargo build -p simlin-engine --all-targets` whenever `file_io` was *not* enabled (`error[E0425]`, `load_dat`/`load_csv` configured out), and survived multiple commits because the workspace build pulls `file_io` into scope via cross-crate feature unification (`simlin-cli` requests `simlin-engine/file_io`).
  The Cargo.toml fix landed in `7cba4ad2`.
  The underlying hazard (GH #925) is gone: what `file_io` gates is `cfg(any(test, feature = "file_io"))`, and the integration tests, benches and examples are the `simlin-tests` package, whose edge onto simlin-formats asks for `file_io`.
  A dev target can no longer break under a missing `file_io` — that entire failure class is gone, and the `#[cfg]`/`required-features` bookkeeping it demanded is gone with it.

  **What remains.** The gap narrows to **lib-only** configurations: nothing gates `cargo check -p <crate> --lib --no-default-features` for the engine crates (or other non-default lib feature subsets), where a `#[cfg(feature = ...)]` mistake in `src/` can still break the build.
  In practice this is caught indirectly by the pre-commit WASM build (src/engine/build.sh's `cargo rustc -p simlin --lib --release --target wasm32-unknown-unknown --crate-type cdylib --no-default-features`, which compiles the engine crates with `file_io`/`schema`/`png_render` off), but that is one point sample, not a matrix, and it is a *release* build of a different crate.
  A workspace `--all-targets` build unifies the features its targets ask for, so it never type-checks the lib with `file_io` off — a matrix step must be `--lib`-scoped to test anything.
- **Suspected fix**: Add a lib-scoped feature-matrix check to the pre-commit hook and/or CI: at minimum `cargo check --lib --no-default-features` and `cargo check --lib --all-features` of the engine crates.
  Optionally `cargo hack --feature-powerset --lib` (bounded).
  Keep within the documented test-time budget ([docs/dev/rust.md#test-time-budgets](dev/rust.md)) — a couple of representative lib configurations, not the full powerset, is the pragmatic choice given the 4-minute workspace cap.
- **Secondary note** (workflow, not a separate item): the original break propagated because multi-agent plan execution structurally trusts the inherited baseline — each subagent verified only its own delta, and several built *with* `file_io` and concluded the base was clean.
  Subagents should verify the exact configuration they will later claim green BEFORE starting, and STOP if the inherited baseline is already broken.
- **Owner**: unassigned
- **Last reviewed**: 2026-07-10

### 61. CLAUDE.md files decaying from orientation docs into append-only changelogs

- **Component**: docs / process (`src/simlin-engine/CLAUDE.md`; the `project-claude-librarian` / `maintaining-project-context` skill)
- **Severity**: RESOLVED (the documentation commit that closes the `compiler-unification-v2` branch, `doc: engine map, ledger and evergreen design docs`)
- **Description**: `src/simlin-engine/CLAUDE.md` is a scannable map -- one bullet per pipeline stage and per `db/` file, each under about 120 words, with the standing invariants and the test that pins each -- and carries no "Last updated" stamp (`scripts/check-docs.py` refuses one) and no history (the root `CLAUDE.md`'s comment standards: documentation is evergreen, never a changelog).
  The standing rule that keeps it so: a per-delta update to a CLAUDE.md rewrites the surrounding bullet as if the code had always been this way; it never appends a paragraph narrating the change, and a bullet that grows past a screen is split, not extended.
  An epic's history lives in its design plan (`docs/design-plans/`), which is where the compiler-unification plan's ledger and divergence lists are.
- **Owner**: unassigned
- **Last reviewed**: 2026-09-03

### 62. Implementation plans back-load all real-corpus validation into the final phase

- **Component**: process / workflow (the `writing-implementation-plans` / `execute-implementation-plan` skills; `docs/implementation-plans/`)
- **Severity**: medium
- **Description**: Implementation plans tend to defer all real-corpus numeric/structural validation to the last phase, which hides latent pre-existing blockers until most dependent work is already layered on top.
  Concretely, in the Vensim macro epic two latent defects — GH #554 (false `init->init` macro recursion) and a #554-class `DELAY N`->`delayn` variant — *blocked acceptance criteria* but only surfaced in Phase 7, the first phase to exercise the renamed-builtin / stdlib-module-collision path against real models (C-LEARN, metasd), after five phases of dependent work.
  A cheap corpus smoke run against the Phase 1-2 datamodel would have surfaced #554 far earlier and reduced rework risk.
  A second symptom: discovering a known *bug-class* of latent blockers mid-plan triggered serial stop-and-ask round-trips even though both #554-class decisions were the same class with the same answer.
- **Suspected fix**: Future implementation plans should **interleave an early, cheap real-corpus smoke validation** (run against the earliest phase that produces a runnable artifact) rather than back-loading all corpus validation into the last phase; and plans should **pre-authorize fixing a known bug-class of latent blockers** discovered during corpus validation, to avoid serial stop-and-ask round-trips for what is provably one decision.
  This is guidance for the plan-authoring skills, not a code change.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-15

### 63. Implementation-plan directory committed only at branch finish, untracked during execution

- **Component**: process / workflow (the `writing-implementation-plans` / `execute-implementation-plan` / `finishing-a-development-branch` skills; `docs/implementation-plans/`)
- **Severity**: low
- **Description**: For the Vensim macro epic, the design plan was committed at the branch's merge-base (`86cc7fcb`), but the 8-file `docs/implementation-plans/2026-05-13-macros/` directory (phase_01..07 + test-requirements.md) that drove 40+ commits stayed **untracked in git** for the entire execution and was only committed at the very end (`d44d32fa`, "doc: add Vensim macro support implementation plan") during the finishing step.
  Consequences: reviewers of intermediate commits had no in-repo plan to check the work against, and a lost or compacted session could have lost the plan entirely (it existed only in the working tree).
  Distinct from #407 (which is about pruning *stale* plan content post-merge, not about *when* the plan enters version control).
- **Suspected fix**: Commit the implementation plan at the **start** of execution — the `starting-an-implementation-plan` / `executing-an-implementation-plan` step should commit `docs/implementation-plans/<plan>/` before the first task subagent runs — rather than rescuing it at the `finishing-a-development-branch` step.
  Optionally add a guard in the execute step that refuses to start if the plan directory is untracked.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-15

### 65. Canvas boolean CanvasState not yet migrated onto the tagged-union interaction model

- **Component**: diagram (`src/diagram/drawing/Canvas.tsx`, `src/diagram/drawing/canvas-interaction.ts`)
- **Severity**: medium
- **Description**: (**Resolved** on the canvas-interaction-migration branch; see `docs/design-plans/2026-06-07-canvas-interaction-migration.md`.) The gating prerequisite was satisfied first: a reconciler-level gesture-sequence suite (`tests/canvas-gesture-harness.tsx` + `canvas-gestures-*.test.tsx`, commit 0852bde0) drives the real `<Canvas>` through PointerEvent down/move/up/cancel sequences asserting only on prop callbacks and rendered DOM.
  The migration (commit c2a391a5, fixed by 061320f2) then replaced the boolean modes and loose instance fields with a single `interaction: InteractionState` field.
  One deliberate deviation from the suspected fix below, adjudicated in adversarial review: element/arrowhead/source press resolution (`handleSetSelection`) and pointer-up resolution stay in the shell because they are geometry-dominated; they compose the module's pure helpers and construct union variants directly.
  The reducer's never-shell-driven `elementPointerDown` branch was deleted rather than kept as a parallel model (it was this entry's dual-source-of-truth complaint).
  `reduceInteraction` owns the empty-canvas, creation-tool, pinch enter/exit, and label-drag-start mode transitions.
  Canvas was subsequently converted to a function component (commit fe392c1c) with the same suite as the gate.
- **Suspected fix**: Complete the migration: replace the boolean `CanvasState` modes with a single `InteractionState` field, drive `handlePointerDown`/`handleSetSelection`/`handlePointerCancel` through `reduceInteraction` (applying its effects), and read the union in render instead of the booleans.
  This was deliberately deferred because doing it with behavior-preservation confidence needs end-to-end gesture-sequence tests that drive the Canvas through the React reconciler (pointer down -> move -> up), which do not yet exist; those tests should be written first.
  Continuous pinch/pan/momentum physics stay shell-internal by design.
- **Measure**: `grep -c 'isMovingArrow\|isMovingSource\|isMovingCanvas\|isDragSelecting\|isPinching\|isMovingLabel' src/diagram/drawing/Canvas.tsx` (drops to ~0 reads of the booleans when migrated).
- **Owner**: unassigned
- **Discovered**: Phase 3 Canvas refactor (diagram-react-refactor branch)
- **Last reviewed**: 2026-06-07

### 66. Dead constrain* movement methods on Canvas

- **Component**: diagram (`src/diagram/drawing/Canvas.tsx`)
- **Severity**: low
- **Description**: (**Resolved** in commit dd624051 on the canvas-interaction-migration branch.) The three methods and the `UpdateCloudAndFlow`/`UpdateFlow`/`UpdateStockAndFlows` imports only they used were deleted ahead of the tagged-union migration (#65) so the migration diff stayed small.
  They predated the unified `applyGroupMovement` (`group-movement.ts`), which owns live-preview movement geometry.
- **Suspected fix**: Delete the three methods (and any now-unused helper imports they alone pull in).
  Left in place during Phase 3 to keep that commit scoped to render purity + the interaction model.
- **Measure**: `grep -rn 'constrainFlowMovement\|constrainCloudMovement\|constrainStockMovement' src/diagram --include='*.ts' --include='*.tsx' | grep -v '/lib'` returns nothing.
- **Owner**: unassigned
- **Discovered**: Phase 3 Canvas refactor (diagram-react-refactor branch)
- **Last reviewed**: 2026-06-07

### 67. Connector-error recompute fires on viewport-only project rebuilds

- **Component**: diagram (`src/diagram/project-controller.ts`)
- **Severity**: low
- **Description**: (**Resolved** by the controller's executor model: a viewport persist refreshes no annotations, connector dependencies are fetched by a coalesced `connectors` maintenance item requested only after landed edits, the open, undo/redo and navigation, and drift is computed at render time from the cached dependencies. Kept as a historical pointer.) A sketch-connector/equation consistency check (`ProjectController.attachConnectorErrors`) runs from `updateVariableErrors`, which executes on EVERY project rebuild in `updateProject`.
  It fetches per-variable equation dependencies via the engine's `Model.getIncomingLinks(varName)` -- one async engine call per on-view aux/flow/stock variable (batched with `Promise.all`).
  Because viewport-only settles (pan/zoom) route through `queueViewUpdate` -> `updateProject` -> `updateVariableErrors`, this recompute also fires when connectors cannot possibly have changed.
  For large models (e.g. World3, hundreds of variables) on the Web Worker backend that is N `postMessage` round-trips per pan/zoom settle, adding avoidable latency to the settle's save.
  The feature is correct as-is; this is purely an efficiency refinement.
- **Suggested fix**: (a) Skip the connector recompute on non-content updates by distinguishing viewport-only rebuilds from content/structure edits, or (b) memoize per-variable incoming-links keyed on the serialized model content so pan/zoom settles reuse the prior result.
- **Owner**: unassigned
- **Discovered**: sketch-connector/equation consistency-check work on branch `editor-bug-burndown-2026-07`
- **Last reviewed**: 2026-07-02

### 68. Flaky Hypothesis Tests in pysimlin Due to Slow Input Generation

- **Component**: pysimlin (src/pysimlin/tests/test_json_types.py)
- **Severity**: medium
- **Description**: (**Resolved** by the 2026-08-01 variable-type unification, which rewrote these strategies against the unified `simlin.types` classes -- option 2 below: `graphical_function_strategy` no longer draws variable-length point lists (x points are derived, at most 6 y draws), `stock_strategy`/`flow_strategy`/`aux_strategy` draw flat fields with no nested compat draws, and the `suppress_health_check=[HealthCheck.too_slow]` guard is retained as belt-and-suspenders. Kept as a historical pointer.) Several Hypothesis property-based tests intermittently fail with `FailedHealthCheck` because input generation is too slow.
  The affected tests are `TestJsonRoundtrip::test_stock_roundtrip`, `TestSchemaCompliance::test_flow_validates_against_schema`, and `TestPatchRoundtrip::test_upsert_stock_roundtrip`.
  The root cause is deeply nested composite strategies: `flow_strategy` and `auxiliary_strategy` conditionally invoke `graphical_function_strategy`, which itself draws from two `graphical_function_scale_strategy` instances plus variable-length point lists with constrained floats.
  The `stock_strategy` draws multiple `ident_strategy` lists.
  When Hypothesis explores complex branches (e.g., graphical functions with many points and both scales), generation time can exceed the default health check deadline, causing intermittent failures that are environment-dependent (slower in CI, under load, or in sandboxed environments).
  Possible fixes include: (1) adding `suppress_health_check=[HealthCheck.too_slow]` to the `@settings` decorator on affected tests, (2) simplifying strategies by reducing `max_size` parameters or using `st.builds` instead of `@st.composite` where possible, (3) caching or flattening nested composite strategies to reduce draw overhead, or (4) increasing the `deadline` setting.
  Option 2 is preferred as it addresses the root cause rather than suppressing the symptom.
- **Measure**: Run `cd src/pysimlin && uv run pytest tests/test_json_types.py -x --count=10` (with pytest-repeat) to observe intermittent failures
- **Count**: 3 affected tests (as of 2026-02-24)
- **Owner**: unassigned
- **Last reviewed**: 2026-02-24
- **Note**: Originally filed as a duplicate "### 19"; renumbered to 68 when the other 19 (Rust VDF Parser Boundary Parity) was resolved.
  Entry numbers 20-67 are cross-referenced elsewhere and were left untouched.
