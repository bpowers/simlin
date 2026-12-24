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
- **Count**: 204, of which simlin-formats 126 (as of 2026-12-23)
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
- **Count**: 1,114, of which simlin-formats 795 and simlin-edit 184 (as of 2026-12-23)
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

### 10. `console.log/warn/error` in Production TypeScript

- **Component**: TypeScript packages (diagram, app, engine, server)
- **Severity**: low
- **Description**: `console.*` calls in production TypeScript code, nearly all of them telling of a failure that the user is told of elsewhere or not at all.
  Structured logging would let the hosted app collect them.
- **Measure**: `rg 'console\.(log|warn|error)\(' --glob '*.{ts,tsx}' -g '!*tests*' -g '!*e2e*' -g '!lib*' src/diagram/ src/app/ src/engine/src/ src/server/ -c`
- **Count**: 26 occurrences (as of 2026-12-23)
- **Owner**: unassigned
- **Last reviewed**: 2026-12-23

### 11. TODO/FIXME Comments

- **Component**: all
- **Severity**: low
- **Description**: TODO/FIXME/HACK/XXX comments across the codebase (Rust and TypeScript).
  These represent acknowledged but unresolved work items that should be triaged into tracked issues or resolved.
- **Measure**: `rg 'TODO|FIXME|HACK|XXX' --glob '*.{rs,ts,tsx}' src/ -c`
- **Count**: 19 occurrences across 11 files (as of 2026-12-23)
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

- **Component**: VDF tooling / simlin-formats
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

### 42. Username and project-name validation absent; Firestore document ids escape one slash

- **Component**: server (`src/server/api.ts`, `src/server/models/table-firestore.ts`)
- **Severity**: medium
- **Description**: There is no allowlist regex on usernames or project names at the API layer.
  A username containing `/` registers fine, but Firestore then rejects subsequent `${userId}/${projectSlug}` writes as INVALID_ARGUMENT, bricking the account.
  `firestoreDocumentId` uses `id.replace('/', '|')` (single replace), so an id with multiple `/` is partially escaped, and a username containing a literal `|` could collide with the escaped form of another user's id.
  Pre-existing.
- **Suspected fix**: Apply an allowlist regex such as `/^[a-z0-9][a-z0-9-]{0,38}$/` to usernames (and a similar one to project names) at the API boundary; switch `firestoreDocumentId` to `replaceAll('/', '|')`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 43. Private-project name enumeration via response-shape asymmetry

- **Component**: server (`src/server/route-handlers.ts`)
- **Severity**: medium
- **Description**: `createProjectRouteHandler` returns 404 for projects that don't exist, but 302 (redirect to `/`) for private projects that the requester doesn't own.
  The two responses are trivially distinguishable by an unauthenticated client, allowing enumeration of private project names belonging to a known username.
  Mild risk for an SD-modeling tool but a real information leak.
  Introduced in commit d44d3aea (`#210`).
- **Suspected fix**: Standardise on the same response (e.g. always 404) for "doesn't exist" and "exists privately, not yours".
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 44. populateExamples uses an async predicate in Array.filter

- **Component**: server (`src/server/new-user.ts`)
- **Severity**: medium
- **Description**: `files.filter(async (file) => { ... return stats.isDirectory(); })` returns a Promise from every callback, and Promises are always truthy, so `filter` is a no-op: every directory entry (including non-directories) flows into the subsequent `populateExample` loop.
  The bug is masked today only because each `populateExample` call is wrapped in try/catch and logs failures silently.
  Pre-existing.
- **Suspected fix**: `for await` accumulating into a new array, or `await Promise.all(files.map(...))` followed by a synchronous `.filter`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 45. temp-<uuid> user creation race produces unrecoverable duplicates

- **Component**: server (`src/server/authn.ts`)
- **Severity**: medium
- **Description**: The first-sign-in path is check-then-insert: `findOneByScan({email})` -> if no user, create `temp-<uuidV4()>`.
  Two simultaneous first sign-ins for the same email both insert distinct `temp-` rows, after which every subsequent `findOneByScan({email})` throws `expected single result document, not 2`.
  The recovery branch only handles the temp+real case (deletes temps when a real user exists); two-temps never converge.
  Pre-existing.
- **Suspected fix**: Wrap the check-and-insert in a Firestore transaction that re-reads the email index, or hash the email to a deterministic temp ID so concurrent inserts collide on the primary key.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 46. interceptWriteHeaders patched res.writeHead returns undefined

- **Component**: server (`src/server/headers.ts`)
- **Severity**: low
- **Description**: The replacement `res.writeHead` is an arrow function that ends with `return this as ServerResponse;`.
  In strict CJS module scope `this` is `undefined`, so the patched method returns `undefined` instead of the `Response`.
  The only current caller (`request-logger.ts`) uses `res.writeHead(500)` and discards the return value, so the bug is latent -- but any future caller that chains `res.writeHead(...).end(...)` or relies on the documented `ServerResponse` return type will crash silently.
  Pre-existing.
- **Suspected fix**: Convert the arrow to a regular function (so `this` binds to the response) or capture `res` in the closure and `return res;` explicitly.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 48. ?project= redirect input validation absent

- **Component**: app (`src/app/App.tsx`)
- **Severity**: medium
- **Description**: `urlParams.get('project')` is passed directly to `<Redirect to={projectParam}>` with no shape validation.
  Same-origin browser policy prevents cross-origin redirects, but a value like `?project=//evil.com/page` (or `?project=/foo/../bar`) is a valid same-origin pushState path that fools the subsequent `/\/.*\/.*/` path-shape check in `App.tsx` and routes the user to a confusing or attacker-controlled path.
  Introduced in commit 48a1e10a (`#107`).
- **Suspected fix**: Validate against an allowlist before redirecting, e.g. `if (projectParam && /^\/[^/][^/]*\/[^/]+$/.test(projectParam))`.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 52. NewProject and NewUser submit handlers have no double-click guard

- **Component**: app (`src/app/NewProject.tsx`, `src/app/NewUser.tsx`)
- **Severity**: medium
- **Description**: Both `handleClose` methods schedule the create-project / create-user POST via `setTimeout` without any in-flight guard.
  A second click before the first POST resolves enqueues a duplicate request.
  The server does not enforce uniqueness, so the user can wind up with duplicate projects (or trigger a 409 cascade) on a slow network.
  Pre-existing.
- **Suspected fix**: Add a `submitting` boolean to component state, set it on the first click, disable the submit button while it is true, and reset it in the request's success/error handler.
- **Owner**: unassigned
- **Last reviewed**: 2026-05-08

### 59. disposeProject mutates projectChildren during for-of iteration

- **Component**: engine (`src/engine/src/worker-server.ts`)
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
- **Severity**: low
- **Description**: Neither the pre-commit hook nor CI exercises a Cargo **feature matrix** for the engine crates, so feature-gating bugs in a **library** are invisible to the canonical gate.
  The features: simlin-formats `schema` (default), `file_io`, `ext_data`; simlin-diagram `png_render`; simlin-edit `schema`, `invariants`; simlin-layout `layout_eval`; simlin-tools `schema` (default); and each one's `test-support`.

  A dev target does not break where `file_io` is off (GH #925): what it gates is `cfg(any(test, feature = "file_io"))`, and the integration tests, benches and examples are the `simlin-tests` package, whose edge onto simlin-formats asks for it.
  The gap is **lib-only** configurations: nothing gates `cargo check -p <crate> --lib --no-default-features` for the engine crates (or other non-default lib feature subsets), where a `#[cfg(feature = ...)]` mistake in `src/` can still break the build.
  In practice this is caught indirectly by the pre-commit WASM build (src/engine/build.sh's `cargo rustc -p simlin --lib --release --target wasm32-unknown-unknown --crate-type cdylib --no-default-features`, which compiles the engine crates with `file_io`/`schema`/`png_render` off), but that is one point sample, not a matrix, and it is a *release* build of a different crate.
  A workspace `--all-targets` build unifies the features its targets ask for, so it never type-checks the lib with `file_io` off — a matrix step must be `--lib`-scoped to test anything.
- **Suspected fix**: Add a lib-scoped feature-matrix check to the pre-commit hook and/or CI: at minimum `cargo check --lib --no-default-features` and `cargo check --lib --all-features` of the engine crates.
  Optionally `cargo hack --feature-powerset --lib` (bounded).
  Keep within the documented test-time budget ([docs/dev/rust.md#test-time-budgets](dev/rust.md)) — a couple of representative lib configurations, not the full powerset, is the pragmatic choice given the 4-minute workspace cap.
- **Owner**: unassigned
- **Last reviewed**: 2026-07-10
