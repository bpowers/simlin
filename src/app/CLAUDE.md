# @simlin/app

Full-featured system dynamics application.
Browse existing models, create or import new models, login/logout.

For global development standards, see the root [CLAUDE.md](/CLAUDE.md).
For build/test/lint commands, see [docs/dev/commands.md](/docs/dev/commands.md).
For product design context (users, brand, design principles, tokens), see [docs/dev/design.md](/docs/dev/design.md).

## Key Files

- `App.tsx` -- Root application component and routing.
  Surfaces /session exchange failures as `loginError` on the Login screen (the server answers a JSON `{error}` envelope; parsing is defensive so a proxy's non-JSON body can't make the failure look like a silent no-op, issue #927), and passes `user?.id` to `HostedWebEditor` as `authenticatedUserId` -- the change-signal that lets a deep link to a private project retry a load that raced session restoration (issue #933)
- `Home.tsx` -- Home/dashboard page
- `Login.tsx` -- Authentication UI
- `SigningOut.tsx` -- Signing out while a project that was left is not saved: says that it waits, and after `PatienceMs`, or when the save fails, asks whether to stay signed in or to go without the changes
- `UnsavedNotice.tsx` -- Tells the signed-in user of a project that was left and could not be saved, on whatever page they are, and leads back to it with its changes.
  `e2e/leaving.spec.ts` leaves projects and closes tabs with a slow engine, a slow server and one that refuses.
- `NewProject.tsx` -- New project creation flow.
  A model file that is imported is sent along as it is, for the server to keep, if it is UTF-8 (any other could not be given back byte for byte).
  The form says that it is kept as soon as it is read, and for what, by the table the editor offers the download from (`@simlin/diagram/imported-file`).
  When the server does not keep it, which its answer shows, the person is told before the project opens
- `NewUser.tsx` -- New user onboarding
- `index.tsx` -- Application entry point
- `e2e/` -- Browser journeys through the built app (`pnpm test:e2e`, after `pnpm build`; CI runs them, the pre-commit hook does not).
  `site.ts` serves `build/`, answers the few API calls the app makes, keeps the projects, and can have the engine's worker answer edits slowly or refuse them, so nothing else has to run.
  `diagram-editor.spec.ts` is the diagram editor with a mouse and with fingers, what is seen when a diagram cannot be shown, and six real models painted and compared with the engine's own picture of them.
  `download.spec.ts` imports a Stella file, edits an equation, and holds the download to the file.
  `generated.spec.ts` opens C-LEARN, whose run the worker works out by generated code, or without where the browser refuses that.
  All run in Chromium, Firefox and WebKit (`--project=chromium` for one).
  A host without Playwright's own browsers points `PLAYWRIGHT_BROWSERS_PATH` at a matching tree
- `index-component.tsx` -- The `sd-model` custom element: `HostedDiagram`, a still picture, in a closed shadow root (`e2e/embed.spec.ts`).
  Other people's pages load what it imports, so the Editor and KaTeX stay out of it; `scripts/verify-deploy-build.sh` checks that on the assembled deploy.
  Full lifecycle (issue #931): the shadow root attaches exactly once and is reused across reconnects (SPA hosts move nodes, firing disconnected/connected synchronously); disconnect unmounts the React root so that nothing of it goes on; a username/projectname attribute change while mounted is a project swap and remounts (a React root can't render after unmount, so every mount builds a fresh root); a repeat script evaluation is a no-op -- the first `customElements.define` wins, including its captured script-origin base URL
