# @simlin/diagram

React components for model visualization and editing.
Designed as a general-purpose SD model editor toolkit without dependencies on the Simlin app or server API.

For global development standards, see the root [CLAUDE.md](/CLAUDE.md).
For build/test/lint commands, see [docs/dev/commands.md](/docs/dev/commands.md).
For product design context (users, brand, design principles, tokens), see [docs/dev/design.md](/docs/dev/design.md).

## Hosting Requirements

The `Editor` is mounted by hosts that own the whole page (`src/app`'s `HostedWebEditor` fills a fixed full-viewport shell) and by hosts that give it one box on a page they own (a notebook output cell, possibly several Editors per page).
The Editor is written for the second case and the first falls out of it.

### What a host must provide

- **A container with a definite height.** The Editor root is `position: relative; width: 100%; height: 100%` (`.editor.editorBg`), so it fills whatever box it is given and needs that box to have a real height -- a positioned wrapper `div` with an explicit pixel height is the simplest form.
  Every piece of floating chrome (search bar, detail cards, banners, undo/zoom cards, tool FAB, the toast viewport) is `position: absolute` and anchors to the root; nothing inside the Editor tree uses `position: fixed` or viewport units, and the width/height clamps are container-relative (`calc(100% - 16px)`), so a narrow box never has the chrome escape it.
  Those clamps sit on the POSITIONED boxes -- the search bar, the banner, and the details slot `.varDetails` (a flex column carrying the panel width and `max-height: calc(100% - 18px)`; the variable/module/error cards inside it are `overflow-y: auto` flex items that shrink to the cap and scroll -- their `min-height: 0` is belt and braces, since a flex item with non-visible overflow already has a 0 automatic minimum) -- never on a card inside a shrink-wrapped absolute wrapper, where a percentage resolves against the content-sized wrapper (width) or to `none` (max-height).
  `tests/editor-embeddable-css.test.ts` pins the stylesheet shape and enumerates the exemptions (the portaled surfaces, whose viewport-mode rules are fixed -- see Portals; the app-level `AppBar`; the `HostedWebEditor` shell; `reset.css`).
  The panel-width breakpoints are deliberately viewport media queries -- they size the panel by how much room the user has -- and `Editor.tsx`'s `panelWidth()` mirrors them via `window.innerWidth` so the centering math and the rendered panel agree.
  The layout claim itself -- the panel scrolls inside a 400px box and stays edge-aligned with the search bar -- is asserted with a real layout engine by the notebook widget's Playwright journey (`src/notebook-widget/e2e/widget.spec.ts`), because a stylesheet-text test cannot tell a `max-height` that caps from one that computes to `none`.
- **`theme.css`.** It defines every `var(--*)` token the component stylesheets resolve against; without it a colour is invalid at computed-value time, and the diagram, whose painter reads the tokens too, comes out black.
  It also carries `--font-family-base` and the package-wide `prefers-reduced-motion` policy (durations collapse to 0.01ms, not `none`, so `transitionend`/`animationend` still fire), because it is the one stylesheet every host loads -- including inside the `sd-model` shadow root, where page CSS can't reach.
  Hosts that import the package root (`@simlin/diagram`) get `reset.css` and `theme.css` automatically; this works only because BOTH halves of a contract hold: `index.ts` bare-imports them AND `package.json`'s `sideEffects` array lists the compiled entries (`lib*/index.js`, `lib*/StaticDiagram.js`) alongside the CSS globs.
  The array means "ONLY these files have side effects" -- an unlisted JS module is declared pure and bundlers re-export from it without including its body, silently dropping its CSS imports, and a bundle without `theme.css` paints black-on-transparent diagrams.
  `tests/theme-tokens.test.ts` pins the contract.
  Hosts that deep-import (`@simlin/diagram/Editor`, `@simlin/diagram/StaticDiagram`) bypass the root and must import `@simlin/diagram/theme.css` themselves.
- **katex's stylesheet** (`katex.min.css` from the katex package's dist directory) at the host entry (see `src/app/index.tsx`, `src/notebook-widget/src/index.tsx`).
  The package cannot carry it: the Node build stubs only its *own* CSS files (`build-css.sh`), so a third-party CSS import would crash Node consumers of the compiled `lib` output.
- **Fonts.** The `Roboto` (300/400/500) and `Roboto Mono` faces the stylesheets and the diagram's names reference; text falls back to Helvetica otherwise.
  `src/app`'s main page self-hosts the woff2 subsets; the `sd-model` embed (`src/app/index-component.tsx`) links Google Fonts inside its shadow root.

### What a host may omit

- **`reset.css`.** A host embedding the Editor in a page it does not own must not load a page-wide reset into that page, so the Editor's stylesheets never rely on it: the root and every portaled surface (drawer sheet, dialog, menu, autocomplete listbox) pin their own `font-family`/`font-size`/`line-height`, boxes that mix an explicit width with padding declare `box-sizing: border-box` themselves, and the raw elements the tree renders carry the margins/display/font the reset would have supplied.
  `tests/editor-without-reset-css.test.ts` mounts the Editor with only the package's own stylesheets injected and reads computed values.
  Keep new rules on this footing: never add a rule whose correctness depends on the reset being present.
- **A router.** The model-properties drawer's "Exit" is a wouter `<Link to="/">` that resolves wouter's default router when none is mounted, so the Editor mounts outside any `<Router>`; a host with no `/` to go home to passes `showHomeLink={false}` and the link is not rendered (`tests/editor-home-link.test.ts`).
- **The page.** A host that embeds the Editor in a page it does not own passes its box as `portalContainer` so the overlay surfaces render and position inside that box (see Portals); a host that owns the page leaves it unset and they are viewport-level.

### Portals

The drawer, dialogs, menus and the autocomplete listbox render through portals, in one of two modes decided by the Editor's `portalContainer` prop (`components/portal-container.ts`; the surfaces read it from `PortalContainerContext`, which the Editor provides, so a surface rendered outside any Editor -- the app's own menus -- sees the default):

- **Viewport mode** (default, `document.body`): the surfaces are `position: fixed` against the browser viewport -- right for hosts that own the page (the app).
  Their surfaces carry their own typography (above) because they inherit from `<body>`, not the editor root.
- **Contained mode** (any other element -- a host box such as a notebook cell's wrapper): the surfaces are portaled INTO that element and are `position: absolute` against it: the drawer slides in from the box's left edge and spans its height, the dialog overlay covers the box and the dialog centres in it, menus and the listbox are offset from the box's edges.
  This is what lets a host's tokens, `data-theme` and shortcut-scoping attributes on the box reach the surfaces (portaled to `body`, every scoped `var(--*)` is undefined -- a transparent sheet), and it is why nothing here may be `position: fixed` in that mode: JupyterLab's windowed notebook translates its viewport with a `transform`, which turns any fixed box inside it into an absolute one against that viewport.
  The container MUST be a positioned element (it is the surfaces' containing block; hosts usually also give it `overflow: hidden` -- clipping to the box is the intended containment -- and `isolation: isolate` so the surfaces' z-index band stays local).

Only `position` differs between the modes: every other declaration on these surfaces resolves against the containing block the position establishes -- `inset: 0`, the `top`, `left` and `bottom` offsets, percentages (the dialog is `width: 90%; max-height: 85%`, the drawer sheet `max-width: calc(100% - 48px)`, so a strip of backdrop stays exposed for tap-to-dismiss in a 320px viewport or box alike) -- so no rule on a portaled surface may use viewport units.
The anchored surfaces (menu, listbox) compute their offsets from the anchor's rect against the overlay box (`overlayBoxFor` / `anchoredOffsets`: the viewport, or the container's padding box plus its scroll offsets), and the same numbers serve fixed and absolute.
`tests/portal-container.test.tsx` drives every surface through both modes and tables the geometry; `tests/editor-portal-container.test.tsx` pins the Editor's wiring of the prop and reads each mode's computed `position`; the notebook widget's Playwright journey checks the contained drawer's computed tokens and box geometry in a real layout engine.

React routes portaled surfaces' synthetic events through the Editor's React tree, so a pointer press or focus inside one still marks this instance active (see below); ownership of a key event, however, is decided over the DOM `composedPath()`, and a portaled surface is not a DOM descendant of the editor root in either mode -- keys typed while focus is inside the drawer, a dialog or a menu therefore never reach the Editor's shortcuts (the drawer and dialog handle their own Escape).

### Keyboard scoping contract

The Editor's shortcuts (Delete/Backspace, Escape, undo/redo) are handled by a document-level keydown listener, so they work wherever in the editor the focus is.
With several Editors in one document each instance acts only on events that belong to it, decided by the pure `editorOwnsKeyEvent` in `editor-key-scope.ts` over the event's `composedPath()`: an event whose path includes this instance's root (`data-simlin-editor-root`) is its; one whose path includes another Editor's root is not; one whose path reaches no element besides `<body>`/`<html>` (focus is nowhere) goes to the single instance that most recently saw a pointer press or focus enter it (`markActiveEditorRoot`, tracked with capture-phase handlers on the root and released on unmount -- a PAGE-global slot on `globalThis` under a registry symbol (`ACTIVE_ROOT_SLOT` in `editor-key-scope.ts`), not module state, because a notebook loads the widget bundle and this module once per displayed widget, and two module copies each keeping their own "last active" would both claim a `<body>` key; the slot holds an Element or null and must keep that shape across versions); one whose path holds some other element of the host page goes to nobody.
The "never inside an editable element" rule (`isEditableElement`) precedes all of that.
Three things keep focus inside the editor so the first arm usually applies: the root is `tabIndex={-1}` (a click on non-focusable chrome settles focus on it); the root's capture-phase pointerdown handler focuses the root whenever focus is not already inside the editor (or inside the pressed portaled surface) -- capture runs before the browser's mousedown default, so a focusable target still takes focus afterwards, while a press whose default is prevented (the diagram prevents every pointerdown, so clicks and drags on it never focus anything on their own) leaves focus on the root instead of on the host page; and the diagram focuses its container after a click settles, so focus lands inside the editor rather than on `<body>`.
Keys typed with focus inside a portaled surface (drawer, dialog, menu, autocomplete listbox) fall under the fourth arm and reach no Editor's shortcuts.
Hosts that gate their own shortcuts on the event target therefore see the keys of someone at the diagram land inside their wrapper -- with one caveat the notebook widget handles on its side: Lumino (JupyterLab) matches its keybinding selectors against the FOCUSED element before it walks up to an ancestor's `data-lm-suppress-shortcuts`, so a host that relies on that attribute must put it on the focused element itself (the widget stamps every element that receives focus inside it; see `src/notebook-widget/CLAUDE.md`).
A host that needs its own keys never to reach the Editor should ensure focus rests on one of its own elements, since a key on `<body>` still resolves to the last-active instance.
`tests/editor-keyboard-scoping.test.ts` drives every arm with two mounted Editors; `tests/editor-key-scope.test.ts` tables the pure decision.

## Key Files

### Editor and Core Logic

- `Editor.tsx` -- Main model editor: a thin **view binding** over `ProjectController` (see below), a `React.memo` function component.
  It owns only UI/presentation state (selection, dial/drawer/tool/showDetails/variableDetailsActiveTab, and the toast `modelErrors` list) in one `useState<EditorState>` object with a class-parity merge `setState` helper; all project/engine coordination lives in the controller.
  Instance-style state (the controller, its unsubscribe, the open diagram, `lastNavResetSeq`, the `errorKey` WeakMap/counter) lives in a single mutable `refs` object, and a `latest` ref refreshed each render is what escaped callbacks (the controller subscription, the global keydown listener) read so they observe CURRENT props/state.
  The controller is constructed once in a `refs`-init guard (NOT the `useState` initializer, which StrictMode double-invokes and would orphan a second controller); the empty-deps mount effect subscribes to its immutable snapshots (mirrored into one `controllerSnapshot` state field, so `React.memo` re-renders on snapshot identity change), kicks off `openInitialProject()`, and its cleanup disposes the controller and clears `refs.controller` so a StrictMode mount -> unmount -> mount builds a *fresh* controller on the second mount.
  Every mutation is a controller edit.
  What a hand does on the diagram is `scene-canvas/`'s: its session edits a copy of the project on the page's thread and submits the engine's own patch through `controller.enqueueEnginePatch`, so the Editor never works out an edit of the diagram, and `handleSelectionDelete` asks the session for one.
  Details-panel, module and sim-spec handlers call `controller.enqueueModelEdit` with a builder that reads the COMMITTED variable or specs at dequeue (`enqueueVariableEdit` skips a submission identical to the latest pending one for the same variable and field set).
  A panel's text fields are sent as one operation per changed field (`setEquation`, `setUnits`, `setNotes`; `panelFieldOps`) and its lookup as `setLookup`, never as an upsert of the variable: an upsert has to spell everything the edit does not change, and the panel has one equation's text, not an arrayed variable's dimensions and elements.
  Viewport changes (settled pan/zoom, resize, centering, zoom bar) call `controller.setViewport`.
  LaTeX and the downloads run through `controller.query`, so a download has every edit in it that was made before it.
  Handlers read the controller's CURRENT snapshot (`currentSnapshot()`), never the React-state mirror, which lags a render behind an enqueue.
  Navigation handlers call the controller's `drillIntoModule` / `navigateBack` / `navigateToLevel` and apply only the UI consequences (selection/showDetails/selectedTool) from the returned `NavigationOutcome`.
  Handlers passed to memo'd children (`SceneCanvas`, `Status`, `UndoRedoBar`, `ZoomBar`, `BreadcrumbBar`, the detail panels) are `useCallback`-stable reading through `latest`, so those memos hold on the pan path.
  Optional `onSelectionChanged?: (idents: string[]) => void` prop fires from a post-commit `useEffect` keyed on the committed `selection` whenever it changes (used by the notebook widget's `WidgetApp` to publish the selection to the kernel; `HostedWebEditor` in `src/app` does not subscribe).
  A `prevSelection` ref compared with `setsEqual` keeps it from firing on initial mount, and an undo/redo that rebuilds a content-equal (but referentially new) Set fires nothing.
  The effect reads the already-committed `selection`, so no `setTimeout(0)` deferral is needed; it never runs after unmount, so no timer-cancellation is needed.
  This fires for *every* committed selection change -- not just clicks routed through `handleSelection`, but also selections cleared by a delete and resets on module drill-in/back. (A normal undo/redo preserves the selection and fires nothing; the selection only resets when the viewed model disappears from the restored project -- the controller bumps `navResetSeq`, which a second post-commit effect observes to clear selection/details/tool.) Optional `onDeleteProject?: () => Promise<void>` prop: when set and not `readOnlyMode`, `getDrawer()` forwards it to `ModelPropertiesDrawer` as the drawer's destructive "Delete project" action (hosts backed by a non-deletable project -- the notebook widget, embeds -- leave it undefined).
  Optional `importedFile?: ImportedFile` is the file the project was imported from, for a host that keeps it: the drawer then offers that file with the project's changes in it (`Project.saveInto`), beside the new XMILE file that every host has.
  It is read before the engine is asked, whose edits would otherwise wait for the network.
  Optional `showHomeLink?: boolean` (default true) is forwarded to the drawer to hide its "Exit" link for hosts with no `/` route (see Hosting Requirements).
  Optional `portalContainer?: HTMLElement` (default `document.body`) is provided through `PortalContainerContext` to every portaled surface (see Portals).
  Optional `initialViewport?: Viewport` (`{ viewBox, zoom }`) opens the root model's first view at that viewport instead of the stored one -- forwarded to the controller config, which splices it into the first published project and round-trips it view-only (no undo entry, no save; see `ProjectController.openInitialProject`) -- (a carried viewport also turns the diagram's mount-time offscreen re-center off, `recenterOffscreenOnMount={initialViewport === undefined}`: the user's own framing is never yanked back, while a viewport that came from data keeps the issue #52 safety net) and optional `onViewportChange?: (modelName, viewport) => void` fires from a post-commit effect keyed on the controller snapshot whenever the viewed model's committed viewBox/zoom changes by value (first render with a view, each settled gesture, an idle resize, module navigation), never per gesture frame and never for a content-equal republish.
  Together they let a host that remounts the Editor on new project bytes (the notebook widget on a kernel push) carry the user's live pan/zoom -- which a pan alone never persists -- across the remount; hosts that mount once per project leave both unset (`tests/editor-viewport.test.ts`).
  The root `<div>` carries `data-simlin-editor-root`, `tabIndex={-1}` and capture-phase pointerdown/focus handlers that mark this instance active for the keyboard-scoping contract (Hosting Requirements; `editor-key-scope.ts`); the document keydown handler consults `editorOwnsKeyEvent` before acting and the unmount cleanup releases the root.
  The same capture-phase pointerdown sets `refs.gestureLive` (cleared by window-level capture `pointerup`/`pointercancel`/`contextmenu` listeners and a window `blur` listener, added in the mount effect and removed in its cleanup) and flushes an open details panel's draft when the press lands outside the details slot (`data-simlin-details-slot`) and the undo/redo bar (`data-simlin-undo-redo`).
  The diagram is loaded beside the project and opened once nothing is on its way to the engine (`openDiagram`); the controller's snapshots are passed to its session before they render, and it gets `pressesDisabled` (`snapshot.undoRedoQueued`).
  When the engine on the page's thread breaks down and the diagram cannot be drawn again, a persistent notice takes its place (`getUndrawableNotice`): everything else goes on, what was done is saved (it says when the last thing was not done), and it is tried again as soon as there is another project or model to draw, so an undo of what it could not draw brings it back.
  Optional `onReload?: () => void` is the Reload action of that notice and of the one shown while `snapshot.engineUnavailable` (default: reload the page).
  Unmounting drops what is on its way, which is right for a host that remounts on another version of the project (the notebook widget).
  A host that goes on without the Editor gives `onClose?: (closed: Promise<boolean>) => void`, and then the unmount submits what is typed in the details panel or the menu, and applies and saves everything first (`ProjectController.close`), through the same `onSave`; `onUnsaved?: (unsaved: boolean) => void` says when there starts and stops being something `onSave` has not taken, a draft in the panel or the menu included, and `initialProjectUnsaved` has the project saved as soon as it is open.
- `project-controller.ts` -- `ProjectController`: the headless, framework-free coordination layer between the Editor and the engine (zero React, zero DOM, no timers).
  State: `committed` (the engine's last acknowledged project), the edit-class `queue` (view edits, model-only edits, viewport persists, undo/redo, engine queries, the initial open; the running item stays at the head until it settles), the live `viewport` per model, the undo history (`MaxUndoSize`), `serverVersion`, the module-navigation stack, and the derived-state inputs maintenance refreshes (the engine's raw error list and simulatability, the sim series, per-model equation dependencies).
  The published `ProjectSnapshot` is immutable and replaced wholesale; its `project` is the RENDERED project (see "Rendered view rule" below) with render-time annotations: active-model equation/unit errors and advisories (`convertErrorDetails`, by kind and severity: a unit error is a unit error, any other Warning is an advisory in `variable.warnings`, which never hides the variable's chart, and the rest are equation errors; each kind carries the engine's bare reason as `details`, never the terminal-formatted `message`, and the panels render `details` in place of the code's description, which is the fallback; empty-starter `hasNoEquations`), sim series on 'main', and connector drift on the rendered view.
  `render()` memoizes on its inputs, so a republish that changes none of them (a save acknowledgment) keeps the project identity, and what is memoized on it.
  API: `openInitialProject`, `enqueueEnginePatch` (an edit of the diagram, which the engine planned), `enqueueModelEdit`, `setViewport`, `undoRedo`, `query`, `requestSave`, `whenIdle`, `close`, `dispose`, and the navigation methods.
  Synchronous multi-step mutations coalesce into one notification via a `batch` depth counter.
  Transient errors go to the host via `onError`; the controller never owns presentation state.
  The `EngineApi`/`EngineModelApi`/`EngineRunApi` interfaces capture exactly the engine surface used, and `openProtobuf`/`openJson`/`save`/`now` are injected via config so the controller is unit-testable against a fake engine.
- `created-variable.ts` -- `createdVariable`: the variable the engine makes for an element that is new to a model, which the rendered model holds until the engine has made it.
- `names.ts` -- The spellings of a variable's name: what is typed into a label without its blank lines (`sanitizeLabelInput`), how that is stored (`storedName`: a line break as `\n`, and a name with a period in quotes), and the one line it is searched for by (`searchableName`).
- `slate-text.ts` -- Slate's types for the panels' plain-text fields, and text to and from their documents.
- `imported-file.ts` -- `ImportedFile`, and the kinds of file a project can be saved into with the format of each (`formatToSaveInto`): the one place that says so in TypeScript.
  A kind that is not listed is not offered, and downloads as XMILE.
- `DownloadButtons.tsx` -- The drawer's downloads: the imported file where there is one, and a new XMILE file
- `DownloadNotes.tsx` -- What came of a download, in a dialog: what the engine says of the file (that it had to be written anew, that it still names a variable the model has no more), or why there is none.
  Not a toast, which lies behind the drawer the download is asked for in
- `ModelPropertiesDrawer.tsx` -- Hamburger-menu drawer: model name, sim-spec fields (start/stop/dt/time units), the downloads, the "Exit" link to `/` (omitted when `showHomeLink` is false), and -- when `onDelete` is supplied -- a `DeleteProjectButton`.
- `DeleteProjectButton.tsx` -- Low-emphasis destructive button + modal confirmation (`Dialog`) that calls `onDelete`; a rejected `onDelete` keeps the dialog open with the error message, a resolved one means the host has navigated away.
  Kept separate so the confirmation state lives in one small, reusable place.
- `VariableDetails.tsx` -- Variable properties/equation panel (stocks, flows, auxes).
  The equation field holds a scalar's equation, or the one equation every element of an apply-to-all variable follows, and nothing else: its text is exactly what a save sends and what the engine's error offsets index, so the dimensions are named in a line beside it (`equationNote`).
  A per-element variable has no equation field; its elements' equations and its EXCEPT default are listed read-only (`elementEquations`).
- `ModuleDetails.tsx` -- Module properties panel: model reference selector, input wiring table, output ports, units/docs editors
- `BreadcrumbBar.tsx` -- Breadcrumb navigation: back arrow + breadcrumb trail when inside a module, hamburger menu at root
- `ModuleIcon.tsx` -- Module tool icon for the SpeedDial toolbar
- `connector-sync.ts` -- Pure functional core (`computeConnectorErrors`) for the sketch-connector / equation consistency check: given a view's elements, the model variables, and each target's equation-derived dependency idents, it returns per-variable `ConnectorError`s (`missingConnector` -- equation references a drawable variable with no connector; `staleConnector` -- a connector whose source the equation does not use).
  The imperative shell is `ProjectController`: a `connectors` maintenance item fetches what the active model's variables depend on (`getIncomingLinksOf`, one message for all of them), and `annotateConnectors` attaches the results at render time as `variable.connectorErrors` (surfaced by the same warning dot as `errors`/`unitErrors` via `variableHasError`, and listed in `VariableDetails`).
  It runs on the RENDERED view, so a connector drawn by a pending edit counts at once; computing against the committed view would flag a phantom missing/stale connector.
  **Invariant**: the equation truth MUST come from `Model.getIncomingLinks` (or `getIncomingLinksOf`, the same of a list), NOT `Model.getLinks` -- `getLinks` *adds* structural flow->stock integration edges (which have no connector) and *omits* a stock's initial-equation deps, so it would produce false positives/negatives; `getIncomingLinks` already excludes builtins/TIME, structural flow<->stock edges, and dotted module-output refs.
  Modules are excluded as check targets (input wiring lives in the references table, not always drawn) and connectors whose source is a module are exempt from the stale check (their `module.output` dep is the dotted ident `getIncomingLinks` drops).
  A target whose equation has a FATAL parse/compile error (`variable.errors` non-empty) is skipped: its AST did not parse so the engine reports no deps, which would spuriously flag every inbound connector as stale -- this relies on `annotateErrors` annotating `errors` before `annotateConnectors` runs in the same render.
  Unit-only errors do NOT skip (the AST is fine, deps are authoritative).
  The brand-new ALL-empty starter model is a separate case: `annotateErrors` takes its `hasNoEquations` branch and skips annotating `errors`, so the per-variable skip cannot catch it -- `annotateConnectors` instead early-returns on `project.hasNoEquations`, suppressing the wall of stale warnings while a fresh sketch is drawn before any equations are written.
- `keyboard-shortcuts.ts` -- Keyboard shortcut handling (`detectUndoRedo`, `isEditableElement`, `isNewlineChord`)
- `editor-key-scope.ts` -- Pure `editorOwnsKeyEvent` (which Editor instance a document-level key event belongs to, over its `composedPath()`) plus the one page-global slot (`globalThis`, registry symbol) recording the most recently active Editor root, shared by every copy of this module on the page; see the keyboard scoping contract under Hosting Requirements
- `StaticDiagram.tsx` -- The diagram of a project's main model as a still picture, with the results of a run in it: what `sd-model` embeds and the website show.
  The scene comes from the project the worker has open (`Project.renderScene`), so a page that only shows a diagram loads one engine; `scene-canvas/` paints it.
- `unsaved-projects.ts` -- What of this page's projects the server does not have, outside any editor: a project that is left is saved while the person goes on elsewhere (`projectLeft`), the browser asks before the page is closed while there is anything and never otherwise, and what could not be saved is kept for `src/app`'s `UnsavedNotice` to show and for `HostedWebEditor` to open again (`takeBack`).
  A project is opened only once it is done being saved from the last time (`whenClosed`): the server's copy would be the one from before.
- `project-saver.ts` -- `ProjectSaver`: saves one project, and when that does not go well looks at what the server has, because a version is only a number: the answer to a save can be lost after it was made, and a project deleted and made again under its name starts over at version 1.
  Nothing is saved over anything but what this page sent or last knew the server to have, compared by content; `lost` is only said when the server cannot be asked.
  Work that was kept starts `inDoubt`, so its first save looks first.
- `HostedDiagram.tsx` -- A project of the server's as a still picture in someone else's page: loads it, says when it cannot, and shows `StaticDiagram`.
  It must not import the Editor, which that page would load as well.
- `ProjectLoading.tsx` -- What is seen where a hosted project will be: that it loads, or why it could not be loaded.
- `HostedWebEditor.tsx` -- Web editor wrapper for `src/app`: the imperative shell over `hosted-web-editor-core.ts` (the framework-free load/save/delete HTTP core, whose load/save functions never reject -- they classify failures: `LoadErrorReason` = unauthorized | other, `SaveErrorReason` = conflict | unauthorized | too-large | lost | other).
  The loaded gate is `!projectBinary || projectVersion < 0`, because version 0 is a legitimate project version (legacy rows carry the proto3 default; a falsy check left them on the loading spinner forever, issue #960).
  Save failures render as a persistent, deliberately non-dismissible banner floating over the loaded editor (issue #928: load failures only render in the pre-load placeholder, so routing save failures there hid them exactly when the user had work to lose), classified by reason: a `conflict` (409) offers "Reload and discard" via the `core.reloadPage()` seam and latches the known-stale version in `staleVersion` so subsequent autosaves carrying exactly that version are suppressed instead of hammering the server (matched by value, not a boolean latch -- a different version deserves one honest POST); `unauthorized` offers sign-in in a NEW tab via `core.openSignInPage()` (a same-tab navigation would unload the editor and destroy the unsaved work being rescued); `too-large` (413) says the changes are not saved while the project is that size and how to keep a copy; `other` states the retry-on-next-edit behavior.
  Both are retried by the next edit.
  A save small enough is sent with `keepalive`, so one that is on its way when the page is closed still arrives.
  Only a later successful save clears the banner and the latch.
  A load that failed `unauthorized` is retried when the host's `authenticatedUserId` prop CHANGES (issue #933: a deep link to a private project can race the host's session restoration and 401 even for the owner) -- at most once per identity change, bounded by stamping each attempt with the identity it was issued under, so a genuinely-forbidden project settles on the error placeholder instead of looping; the prop is never consulted for access decisions (the server owns authorization).
  Also owns `handleDelete` (DELETEs the project route, then full-navigates to the project list via the mockable `core.redirectToHome` seam).
  Passes `onDeleteProject` to `Editor` only when not `readOnlyMode`, and `importedFile` too, which the server gives to the project's owner alone.
  Work that was kept because it could not be saved keeps the kind of that file with it, since the project is not loaded when it is opened again.
  Wraps `<Editor>` in `ErrorBoundary`.
- `ErrorBoundary.tsx` -- Last-resort React error boundary (`getDerivedStateFromError` + `componentDidCatch`) rendering a minimal styled fallback.
  It only catches synchronous render-phase throws; the Editor's async handlers keep their own try/catch because those produce contextual messages and can dispose orphaned engines, which a boundary cannot.
  An optional `resetKey` prop clears the caught error when it changes (via `getDerivedStateFromProps`) so navigating to a different, healthy project recovers from a crash specific to the previous one; `HostedWebEditor` passes the username-and-project-name pair as its `resetKey`.
  Exported from the package index so hosts can wrap their own trees.
- `LineChart.tsx` -- Chart visualization
- `Status.tsx` -- Model-status dot in the search bar: a real `<button>` toggling the errors panel (the former bare `<svg onClick>` was invisible to keyboard and assistive-tech users), with an `aria-label` carrying the status the fill color alone can't.
  Memo'd so pan-frame re-renders bail out.

### Module Logic (Functional Core)

- `module-navigation.ts` -- Module stack types (`ModuleStackEntry`, `NavigateResult`, `BreadcrumbSegment`) and pure functions (`pushModule`, `popModule`, `navigateToLevel`, `breadcrumbSegments`, `currentModelName`).
  Level 0 = main (root).
  Also the model-level gating predicates `isStdlibModel(name)` and `isMacroModel(model)` (true when `model.macroSpec` is set).
- `module-details-utils.ts` -- Module detail utilities: `countModelInstances`, `wouldCreateCycle` (DFS cycle detection), `getAvailableModels` (excludes macro-marked models -- a macro is materialized by the engine, never a selectable module-reference target; macros.AC6.6), `getInputPorts`, `getPublicVariables`
- `module-wiring.ts` -- Module reference array manipulation: `addReference`, `removeReference`, `updateReferenceSrc`, `updateReferenceDst`, `getAvailableSrcVariables`; and a new model's name, read as the engine reads model names (`canonicalModelName`, the engine's `datamodel::canonical_model_name`: canonical, an unnamed model being `main`), which its `AddModel` refuses a taken one of: `isModelNameTaken` and `unusedCopyName`, which the create- and duplicate-model handlers name a new model with
- `module-warning.ts` -- `anyModuleHasModelReference`: suppresses warning dots when no modules have references yet (new model sketching scenario)
- `project-history.ts` -- `advanceProjectHistory(state, snapshot, maxSize)`: newest-first undo history; records a snapshot at the head and discards the redo branch when editing after an undo.
  Used by `ProjectController` (`MaxUndoSize` = 5).

### Test Helpers (`tests/`)

- `fake-engine.ts` -- `makeFakeEngine`/`makeControllerConfig`/`makeGate`/`validProjectJson`/`fakeRun`: an in-memory fake of the `EngineApi`/`EngineModelApi`/`EngineRunApi` surface plus a wired `ProjectControllerConfig`, so `ProjectController` can be unit-tested (`project-controller.test.ts`) without WASM or jsdom.
  Scripts serialized outputs, errors, simulatability, sim runs, per-patch failures and latency (`applyPatchGate`, opened by hand through `makeGate`), and a hook that moves the scripted serialization to the patched state; records applied patches, the engine-call sequence, the most calls in flight at once, dispose calls, saves, and the bytes each reopen was given.
- `tests/support/person.tsx` -- `Person`: hands on the Editor, with a real engine whose answers can be held back or refused.
  It presses, drags, types and clicks; reads what is painted from the calls a canvas gets; and after every step holds the picture to what the engine draws afresh.
  `diagram-behaviours.test.tsx` does with it everything a person can do on a diagram (listed in `docs/design/diagram-canvas-behaviours.md`), `editor-engine-races.test.tsx` what a person does who does not wait for the engine, and `scene-canvas-editor.test.tsx` the opening, the breakdown and the leaving of a diagram.
- `tests/support/stand-in-diagram.tsx` -- What stands in for the diagram in a test of the Editor around it: it hands the test the callbacks the Editor gives the diagram.
- `tests/support/view-edit.ts` -- `editView`: makes a model's diagram into another by one edit, as the patch the engine plans.
- `editor-panel-edits-engine.test.ts` -- The details panels against the real engine: one row per kind of variable a panel opens on, asserting an edit changes the one field it names in the engine's serialized project, through an operation naming only that field, and that undo takes it back.
- `project-controller-memory.test.ts` -- The controller against the real engine on World3: wasm memory, which never shrinks, stays level over many edits, runs, undos and redos.

### The diagram (`scene-canvas/`)

The engine says what to draw (`docs/design/diagram-scene.md`) and what a gesture does, and this directory paints it on one HTML canvas.
Nothing here works out geometry, hit testing or an edit; where it seems to need to, the engine's `simlin-diagram` or `simlin-edit` is the place.

`docs/design/diagram-canvas-behaviours.md` lists what a person can do on it, and `src/app/e2e` has the browser journeys.

- `open.ts` -- `loadEngine`, which loads the engine a second time, on the page's thread, once the worker has its own, and `openDiagram`, which opens a session.
  The Editor imports it apart (`import()`), so the page does not wait for it.
- `SceneCanvas.tsx` -- The React component: the canvas, the name editor over it, and a list of what is in the diagram for screen readers.
  Its canvas is not positioned, so the Editor's panels, which come before it in the page, lie over it.
- `hand.ts` -- `Hand`: presses, taps, double clicks, drags, pans, coasts, pinches and the wheel, as calls of the session, with the window arithmetic of `viewport.ts`.
  The window is the hand's while it moves and the host's once it rests: `onViewBoxChange` is called once, and a window the host changes ends what is moving it.
  A drag is planned once for each frame that is drawn, wherever the pointer is by then.
- `NameEditor.tsx` -- A text field over the label being named.
- `session.ts` -- The copy of the project that a person's hand edits (`@simlin/engine/diagram-document`, on the main thread), and the picture of the model shown.
  An edit lands in it at once and goes to the controller as the engine's own patch (`ProjectController.enqueueEnginePatch`), so no part of an edit is worked out in TypeScript.
  Once no edit is on its way (`ProjectSnapshot.editsQueued`) it is held to the controller's `committed` bytes and takes those where they differ: that one rule covers a refused edit, undo, and an edit made in a panel.
  A copy is only ever opened then, by the Editor and after a breakdown alike: one that lacks an edit on its way gives what it makes next the uid of what that edit makes, and routes a flow to where that edit's stock was.
  A new element is sent together with its first name, so making one is one step of undo and giving up the name leaves no trace.
  The name being typed is the session's (`naming`), because whatever comes next has to finish it first: the field losing the keyboard, and an undo, a delete, the menu (the way out of the project), another model or the end of the session by `leaveName`.
  A name that is refused stays open for the first of these and is let go for the others, and its element keeps the name it was drawn with.
  When the engine breaks down on this thread, what was drawn stays and answers to nothing until the project can be opened again; when that fails too, or it breaks down a few times with nothing done in between, the host is told that the diagram is lost, and whether something was not done.
  A new element and the name being typed are kept through it (`begun`) and made in the copy that is opened next; with none, the element is sent as it was made.
- `picture.ts` -- What is drawn: a scene, with a drag's frame over it.
  Letting go keeps the frame as part of the scene, so an edit builds no new one; `tests/scene-canvas-picture.test.ts` holds that to a scene built afresh after every kind of drag.
- `paint.ts` -- Paints a picture on a 2D context: the colours and widths of each of the contract's paints, results, warning dots, the selection, a drop target, the selection box.
  Paths are kept by the shape they are of, so a frame builds only what it changes.
- `paper.ts` -- The diagram on paper: the engine's own SVG of it, cut to what the window shows, with results and warnings over it.
  It is there from the browser's `beforeprint` to its `afterprint`, and the print rules of `SceneCanvas.module.css` and `Editor.module.css` show it in place of the canvas and hide the rest of the editor.
- `sparkline.ts` -- The lines of a variable's results, thinned to what can be seen at the greatest zoom.
- `keep-painted.ts` -- Paints again when what a canvas is painted with changes though its scene does not: the theme, the fonts, the screen's resolution.
- `viewport.ts` -- The arithmetic of the window: pans, zooms, coasts, pinches, resizes, and whether a diagram is out of sight.
- `Contents.tsx` -- The list of what is in the diagram, for screen readers.
- `theme.ts` -- The colours, read from the tokens of `theme.css` as they apply to the canvas.

### UI Components (`components/`)

Material-style UI component library (40+ components): Accordion, AppBar, Button, Card, Dialog, Drawer, etc.

Notable semantics: `Dialog` gives the keyboard's focus back to what had it when it opened, and an Escape that a dialog has handled is not the `Drawer`'s under it.
`SpeedDial`'s open dial is a `role="group"` of directly-tabbable, `aria-label`ed tool buttons -- NOT an ARIA menu (no roving focus or arrow-key navigation, and the former menu/menuitem pair was structurally invalid).
`IconButton` renders an `<a>` with the button styling when given `href` (a `<button>` nested in an anchor is invalid interactive content); `disabled` is ignored in href mode, styling included, so a link never looks disabled while remaining keyboard-navigable.
`TextField` mirrors `error` to `aria-invalid` and points `aria-describedby` at its helper text so errors aren't color-only; both sit before the `inputProps` spread so a consumer managing its own association can override them.

## Invariants

The project/engine invariants live in `ProjectController` (`project-controller.ts`); the Editor-side ones describe rendering and UI-state consequences.
Both are load-bearing.

- **Live viewport ownership** (`Hand`, issue #707): while a pan, a coast, a pinch or the wheel moves the window, it is the hand's, and the host is told once, when it rests; a resize meanwhile leaves it alone.
  An idle resize, and the fit when a diagram opens, are told at once.
  A new gesture takes over the window as it is, and tells of the two as one.
  A stored zoom outside `viewport.ts`'s `[MIN_ZOOM, MAX_ZOOM]` (`isRenderableZoom`) comes from data (an unset 0, or a file that recorded a percentage where a factor belongs -- `view.zoom` is a FACTOR, 1.0 = 100%, and the engine's XMILE reader converts the spec's percentage), so it is read as 1, not clamped to an edge that is equally unreadable.
- **A window the host moves wins** (`Hand`, issue #707): a view whose offset or zoom differs by VALUE from the last one known (the search centring something, module navigation, the zoom buttons) is taken at once, and ends the gesture or coast that was moving the window; a content-equal republished view ends nothing.
- **Rendered view rule** (controller): the rendered view of model M is the next view of the last pending edit targeting M, else committed M, with the live viewport for M overlaid.
  An enqueue publishes it synchronously, so nothing blinks between pointer-up and the patch landing, and a landing or a rollback republishes.
  There is no separate optimistic apply and no live-view merge: every view that renders goes through this rule.
  Views of other models render the same way, so drilling into a module while a parent edit is pending keeps the parent's pending view.
  Every rendered element's `ident` is its name's (creates and renames set it), and while a pending view renames a committed variable (a named element whose uid is on the committed view under another canonical name) the rendered MODEL names that variable by its new ident, with its committed content and annotations, and connector dependencies are mapped onto it.
  While a pending view creates a named element (a uid not on the committed view, under a name no variable keeps), the rendered model holds the variable the engine will make for it (`createdVariable`), while an orphan element an import left (on the committed view, with no variable) still resolves to nothing.
  So the diagram's results and warnings, the search and the details panel all see the model the queued edits will produce, and a failure renders the committed idents again.
- **One executor; an edit is one atomic patch** (controller): every engine call (patches, serialization, error and dependency queries, sim runs, the reopen for undo, LaTeX and XMILE queries) runs inside an executor item, and no engine reference is held across an await outside one.
  An edit of the diagram is ONE patch, an `editView` of the elements it changes and removes, from which the engine derives the renames, deletes, creates and stock lists as it applies it.
  A model-only edit builds its payload from the committed project at dequeue, so a field it echoes (a module's references, in an `upsertModule`) is never stale; a details-panel edit names only the fields it changes and echoes nothing.
  libsimlin applies a patch atomically, so the model and the view land together or not at all.
- **A failed edit rolls back** (controller): a failed VIEW edit (an engine rejection, the project not open) truncates every later view edit and undo/redo (each was planned on the failed edit's optimistic view), renders committed, and reports ONE error naming how many later edits were discarded.
  Model-only edits, viewport items and query items survive: a model-only edit builds its payload from committed state at dequeue, so an unrelated failure does not invalidate it and discarding it would silently lose typed text; one targeting a variable a discarded edit would have created fails at dequeue with its own error.
  A failed MODEL-ONLY edit (a builder throw, an engine rejection) only reports: no edit was planned on it, so nothing is truncated; an undo queued behind it with `afterQueuedEdits` is discarded, since it was meant for that edit's change and would otherwise undo an older one.
  A patch that applied but could not be read back (serialization or `projectFromJson` failing) resyncs committed BEFORE its fate is decided -- the item keeps rendering its next view meanwhile, so handlers may plan on it: a re-read that succeeds means the edit landed (history records it; nothing is discarded or reported); a reopen of the snapshot at the history cursor means it failed, and it fails AFTER the swap, so every view edit planned on it, including those enqueued while the reopen ran, is discarded; a failed reopen latches `engineUnavailable` (see "Engine lifecycle").
  A viewport persist resyncs the same way without recording history and reports nothing: a reopen loses only viewports, which it persists again.
  A rejected viewport persist renders the committed viewport again unless a newer one was set meanwhile.
  Never commit a view whose patch failed: that saves a diagram whose elements name variables the model lacks.
  Enqueue refuses a view edit while an undo/redo is queued -- quietly, since it could only be dropped once the undo lands -- and a window with a non-finite coordinate (#818).
- **History and saves** (controller): each landed edit records exactly one history entry (none when its serialized bytes equal the head), through `advanceProjectHistory` (project-history.ts), which discards the redo branch.
  Viewport items and the open record nothing: viewBox/zoom are serialized into the protobuf, so recording them would let a single momentum flick evict every real edit from the `MaxUndoSize` (5) buffer.
  Landed edits and undo/redo request a save; viewport items do not, except the ones an undo or redo queues to keep the windows it found.
- **Maintenance is coalesced and bounded** (controller): save serialization, error refresh, connector dependencies and sim runs are at most one pending run per kind, run when no edit-class item is queued, or after `MaintenanceEditBound` (5) consecutive items or `MaintenanceTimeBoundMs` (5 s) of continuous edit work, so a burst of edits costs one sim run and one save and a sustained stream of slow edits cannot starve saving.
  Results are what the user waits for, so while the model's last run took no longer than `QuickRunBoundMs` (250 ms) they come ahead of what is slower than they are: a pending run goes after the save and before the errors and connectors, and an edit of an equation or a table with nothing queued behind it runs right after its patch, before the project is read back (`runBeforeReadBack`).
  That run is the pending one, taken early: whatever keeps a run from being asked for (`requestMaintenance`) keeps this from being made.
  A change of the run's settings is saved first, since how long the last run took says nothing of the next.
  Never do that for a view edit: until the read back, the rendered model has the variables it had, and a view edit renames, creates and deletes them, so new results would find no variable to attach to.
  A slower run goes last, because the save, undo and everything the diagram shows would wait for it.
  An engine that such a run brings down fails the edit as any read back that fails does.
  A landed edit that leaves a model's variables as they were requests only the save: a view feeds no simulation, diagnostic or equation dependency.
  Whether an `editView` changed them is known only once the project is read back (`sameVariables`).
  A run publishes a new Series object only for a variable whose results changed (elementwise, NaN equal to NaN) and keeps the previous data map when none did, and the per-variable arrays the rendered project attaches (`groupSeriesByIdent`, `projectAttachSeries`) are derived once per such change and reuse unchanged variables' arrays: the painter keeps a sparkline's path by that array, so a landed edit or an unchanged rerun builds none again.
- **Undo gating** (controller + Editor + diagram): undo/redo are edit-class items.
  `canUndo`/`canRedo` are false while an edit or undo/redo is queued (`undoRedo` refuses then), `handleUndoRedo` refuses while a pointer press inside the editor is live (`refs.gestureLive`, cleared by window-level capture `pointerup`/`pointercancel`/`contextmenu` and window `blur`, so a press released over the host page, outside the browser, or into a context menu never leaves undo refused), and the diagram ignores presses while `undoRedoQueued`, as the Editor does a Delete, with no side effects and nothing said.
  A name being typed is finished first (`DiagramSession.leaveName`), and an undo waits for its edit.
  An open details panel's draft is the user's latest change.
  Undo submits it first and queues the undo behind its edit (`undoRedo('undo', { afterQueuedEdits: true })`): the undo takes the draft back and a redo restores it; if the draft's edit fails, the undo is discarded with it.
  Redo goes the other way: the redo is queued first and the draft submitted behind it, so the draft (built from committed state at dequeue) lands on the redone project and neither is lost -- submitting first would record the draft and discard the redo branch.
  The UndoRedoBar keeps focus on press (a blur would commit the draft and disable the button before the click) and is exempt from the pointerdown flush.
  Landing opens the restored snapshot in a new engine and disposes the old one only after the new one serializes, and resets navigation to 'main' when the viewed model is gone.
  Undo and redo take back edits, not where the user is looking: every model keeps the window it has on the screen (`keepWindows`), also when what was undone is out of sight, and the save carries those windows.
- **Version bookkeeping** (controller): `serverVersion` is the last server-ACKNOWLEDGED integer version: seeded from `initialProjectVersion`, advanced only by a successful save's returned version, and the SOLE source of the `currVersion` a save sends; local edits, view updates, and undo/redo never move it (undo restores older content, but the server still holds the version it last acked).
  Never derive the save version from a count of local changes: issue #958 was ~100 unsaved edits drifting such a counter past the next integer, producing bogus 409s after session recovery and a silent-overwrite hazard on version collision.
- **Details panels are keyed by the selected variable's committed content** (Editor render): VariableDetails/ModuleDetails seed their Slate editors from props in **lazy `useState` initializers** (one run per mount), so key-driven remounts -- not prop-sync effects -- are what refreshes them.
  `detailsPanelKey` is the model name and the selected element's uid plus its variable's user-editable committed content (equation, units, documentation, table; a module's model reference and references) plus the read-only flag plus the snapshot's `restoreSeq`, which moves only when an undo/redo lands: restored content can equal the content the panel was seeded from -- a draft's edit landed and was undone before a render -- and the panel must still drop that text.
  While the panel reports a draft (`onDraftStateChange`) the Editor HOLDS its key, so a landed edit -- to this variable, or one that rewrites it, as a rename of a name its equation references does -- never remounts the panel over text that is unsubmitted or submitted but not landed; the key advances once the panel reports no draft (its drafts landed, or were cancelled), and a different selected element, an undo/redo landing or a read-only flip remount at once.
  A field's draft is its text when that differs from its BASE -- what this panel last submitted for the field, or the seeded text if nothing was (`draftText`) -- and a submission carries only drafts; Save and Cancel are enabled exactly while a draft exists, and Cancel (or Escape) puts every field back to its base, so it releases the hold without turning a field whose submission is still pending into a draft of the committed text that submission replaces.
  So a field the user left alone is never echoed back, even when the held panel fell behind committed content (a rename rewrote its equation), while a field changed back after a submission (typed, flushed, cleared while the edit is in flight) is a draft that holds the panel, though it equals the seeded or pre-landing committed text; otherwise its in-flight edit would land over it with no notice.
  The panel handlers resolve whether a submission landed, and one that did not stops being the base (the field falls back to its committed text, so the text can be submitted again).
  The Editor keeps the latest pending submission per element (model, uid) and field (`refs.pendingPanelSubmissions`) until its edit settles, and a panel mounting meanwhile (reopened on the element, or remounted) seeds those fields from it and takes it as their base -- falling back the same way if it does not land -- so it never shows the text the submission is replacing.
  The key and the hold both include the model name, since a uid is unique only within its model.
  While an undo/redo is queued the panels render read-only, as the diagram ignores presses: the undo's landing remounts them, which would discard text typed meanwhile.
  It deliberately excludes the variable's ident (a rename, pending or landed, changes nothing a panel seeds), errors (VariableDetails decorates the underline from props, and only while a field shows exactly the committed text), sim data, connector drift and every global counter: an unrelated edit landing while the user types must not remount the panel and discard the draft.
  A press on the diagram does not blur the panel (its default is prevented), so the Editor's capture-phase pointerdown calls the panel's registered flush (`registerDraftFlush`) before the press reaches the diagram, enqueueing the draft's edit ahead of the gesture's; `enqueueVariableEdit` drops a submission identical to the latest pending one for that variable (the blur that may follow) and enqueues any other: a draft changed and changed back while its edits are pending must still land as its last text.
  A model-only edit resolves its variable at dequeue through the element: the uid it was enqueued for, looked up on the COMMITTED view, names the variable, so an edit enqueued while a rename was pending targets the renamed variable once the rename lands and the original one if it rolled back.
- **Names** (`DiagramSession`): a default name is one that no variable and no element of the session's copy has, and the copy holds every edit on its way.
  A typed name that is taken is refused in the open editor, and nothing is submitted.
- **Save flush releases `inSave` in a `finally` block** (controller): the executor's save item only serializes; `flushSave` hands the bytes to the host outside the executor, because a network save must not hold edits back.
  A thrown save (e.g. host-side network failure) must not leave `inSave === true`, otherwise every subsequent save silently queues forever.
  A save requested while one is in flight queues exactly one flush of the LATEST bytes, which reads the live `serverVersion` when it runs, so a save that errored leaves the still-valid version in place for the next attempt and a successful one hands its returned version to the flush.
- **Engine lifecycle / StrictMode safety** (controller + Editor): the controller's `disposed` flag latches once.
  `dispose()` settles every queued item as not landed except the one whose engine calls are in flight (`runningItem`, tracked explicitly: an item enqueued in the same tick has not started and settles now), an item pushed afterwards settles at once, and the engine is released when the running item returns (`dispose()` awaits the executor) or at once when the executor is idle.
  The continuations that can install an engine (the open, an undo's reopen, a resync's reopen) check the flag and release that engine instead, so an open racing a dispose releases its own engine.
  When a resync cannot reopen the project the controller latches `engineUnavailable`: it releases the engine, settles everything queued as not landed, drops pending maintenance, and refuses every later edit, undo/redo and query quietly; the Editor shows ONE persistent notice (changes can no longer be saved; Reload) instead of a toast per refusal.
  The Editor constructs a controller once in its `refs`-init guard and its mount effect rebuilds one whenever a prior cleanup disposed and cleared it, so a React 18 StrictMode mount -> unmount -> mount cycle builds a *fresh* controller on the second mount.
- **Module navigation stack** (controller): the controller owns `modelName` and an immutable `modelStack` of `ModuleStackEntry` (each storing the child model name, module ident, and the parent's selection/viewBox/zoom).
  All navigation goes through `pushModule`/`popModule`/`navigateToLevel` pure functions.
  Navigation need not wait for the queue: back/level restore the parent viewport through `setViewport` (it renders at once and persists through a viewport item for the restored model), error annotations re-scope at render, and a connector-dependency refresh is requested for the newly active model.
  The methods return a `NavigationOutcome` with the selection the Editor should adopt.
  The undo-driven navigation reset (restored project lacks the viewed model -> reset to 'main') bumps `navResetSeq`; a post-commit `useEffect` in the Editor clears selection/details/tool exactly once per bump (an ordinary undo preserves them).
- **Read-only capability gate** (Editor, issue #935): the Editor has ONE mutation predicate, `isReadOnly()` = `readOnlyMode || isStdlibModel(modelName())`, and a narrower `isModelLocked()` = `stdlib` for panel-OPEN affordances -- a read-only viewer (`readOnlyMode`, the app's "viewing someone else's public project" state where the host makes saves no-ops) keeps inspection: opening VariableDetails/ModuleDetails to READ works, but the panels receive `readOnly` and render non-editable (Slate `readOnly`, hidden Delete/Cancel/Save, disabled model-ref select, static wiring text, inert lookup).
  Every op-building handler ALSO early-returns on `isReadOnly()` as defense in depth, so no wiring mistake can mutate a read-only project; undo/redo and sim-specs are PROJECT-scoped and gate on `readOnlyMode` alone (undoing a parent edit while viewing a stdlib model stays legal).
  Preserved capabilities: selection, pan/zoom, drill-in navigation, details-for-inspection, sim runs, download.
  The details-panel key includes the read-only flag, so a mid-session `readOnlyMode` flip REMOUNTS an open panel (re-seeding its Slate editors -- in-flight text is deterministically discarded); a flip to read-only also clears `selectedTool`/`dialOpen` via a prev-value-guarded effect so flipping back never resurrects an armed tool.
  The indication is the persistent "View only" pill rendered in-flow inside the search bar from the CURRENT prop each render (the former mount-latched toast went stale when ownership resolved after mount).
  The diagram takes a `readOnly` prop, with which a hand on it only selects, looks around and opens modules.
- **Module patches target `modelName`** (Editor op-builders): module creation and editing patches use the controller's active `modelName` (not hardcoded 'main'), so operations work at any nesting depth.
- **Module warning suppression**: When no module in a model has a model reference, warning indicators are suppressed on all modules.
  This prevents a wall of warnings during initial module layout.
- **Post-commit selection callback runs in a `useEffect`, not `setTimeout(0)`** (Editor): `onSelectionChanged` fires from a post-commit effect keyed on the committed `selection` (covers clicks, deletes, navigation resets), guarded by a `prevSelection` ref + `setsEqual` so it does not fire on initial mount and ignores content-equal Sets.
  It reads the already-committed state and never fires after unmount, so no deferral or timer cancellation is needed.

## Gotchas

- **Module upsert is full replacement**: The engine does full variable replacement on `upsertModule`, not merge.
  The handlers that change a module's model or its references must send the complete module state (modelName, references, units, documentation) in every patch; a module's units and documentation alone go through `setUnits` and `setNotes`.
- **projectOps ordering**: `AddModel` in `projectOps` is processed before model-level `ops`, allowing atomic create-and-reference in a single patch.
  `handleCreateModelForModule` relies on this ordering.

## Additional Documentation

- `LAYOUT.md` -- Comprehensive layout and architecture documentation for the diagram package
