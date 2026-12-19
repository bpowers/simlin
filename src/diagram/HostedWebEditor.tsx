// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import { baseURL } from '@simlin/core/common';

import { Editor, ProtobufProjectData } from './Editor';
import Button from './components/Button';
import CircularProgress from './components/CircularProgress';
import { ErrorBoundary } from './ErrorBoundary';
import {
  LoadErrorReason,
  ProjectEndpoint,
  SaveErrorReason,
  loadProject,
  projectApiPath,
} from './hosted-web-editor-core';
// Imported as a namespace so the delete-flow navigation and DELETE go through
// `core.*`, which a test can intercept with a spy (jsdom's
// window.location.assign is itself non-spyable).
import * as core from './hosted-web-editor-core';
import { ProjectSaver } from './project-saver';
import { discard, projectLeft, setUnsaved, takeBack, whenClosed, type KeptProject } from './unsaved-projects';

import styles from './HostedWebEditor.module.css';

interface HostedWebEditorProps {
  username: string;
  projectName: string;
  embedded?: boolean;
  baseURL?: string;
  readOnlyMode?: boolean;
  // Forwarded to Editor: gates the module-creation tool. The app supplies this
  // from its build environment so production hides the still-maturing feature.
  moduleCreationEnabled?: boolean;
  // The host's signed-in user id (undefined while signed out or still unknown).
  // The server owns authorization -- this is never consulted for access
  // decisions; a CHANGE in its value is the signal that a load which failed
  // with an auth-shaped status may now succeed. On a deep link to a private
  // project the first GET can race the host's session restoration (Firebase
  // identity -> POST /session) and 401 even for the owner; when the host later
  // commits the signed-in user this prop changes and the shell retries the load
  // -- at most once per identity change, so a genuinely-forbidden project
  // settles on the error placeholder instead of looping (issue #933). Embeds
  // and other anonymous hosts simply leave it undefined.
  authenticatedUserId?: string;
}

// A save failure the loaded editor must keep visible until a later save
// succeeds (issue #928): load failures only render in the pre-load placeholder,
// so routing save failures there made them invisible exactly when the user had
// work to lose.
interface SaveFailure {
  reason: SaveErrorReason;
  message: string;
}

// A load failure the pre-load placeholder renders. The reason is retained so
// the auth-recovery retry (issue #933) can distinguish auth-shaped failures
// from genuinely-missing projects.
interface LoadFailure {
  reason: LoadErrorReason;
  message: string;
}

export function HostedWebEditor(props: HostedWebEditorProps): React.ReactElement {
  const { username, projectName, embedded, readOnlyMode, moduleCreationEnabled, authenticatedUserId } = props;

  const [loadFailure, setLoadFailure] = React.useState<LoadFailure | undefined>(undefined);
  const [projectBinary, setProjectBinary] = React.useState<Readonly<Uint8Array> | undefined>(undefined);
  const [projectVersion, setProjectVersion] = React.useState<number>(-1);
  const [saveFailure, setSaveFailure] = React.useState<SaveFailure | undefined>(undefined);
  const [newDiagramEditor, setNewDiagramEditor] = React.useState(core.choseNewDiagramEditor);
  const handleNewDiagramEditorChange = React.useCallback((on: boolean): void => {
    core.rememberNewDiagramEditor(on);
    setNewDiagramEditor(on);
  }, []);
  // Set when a save 409s: the server has a newer version than `currVersion`.
  // The editor's controller sends its last server-ACKNOWLEDGED version and
  // only learns a new one from a successful save (render-cache drift can no
  // longer leak into it -- issue #958), so every autosave after a conflict
  // carries exactly this stale version and would just 409 again -- handleSave
  // suppresses those instead of hammering the server. Suppression matches the
  // exact version rather than latching a boolean as defense in depth: if a
  // different version ever did arrive, it deserves one honest POST (and a
  // re-arm at the new value on another 409) rather than silent suppression.
  // Cleared on a successful save and irrelevant after the reload recovery.
  const staleVersion = React.useRef<number | undefined>(undefined);

  // The project came from what could not be saved the last time it was left.
  const [takenBack, setTakenBack] = React.useState(false);
  // What the last save could not save. Kept beside the state, which is gone
  // when the project is saved after it was left.
  const failed = React.useRef<{ reason: SaveErrorReason; data: ProtobufProjectData['data']; version: number }>(
    undefined,
  );
  const saver = React.useRef<ProjectSaver>(undefined);

  const getBaseURL = (): string => props.baseURL ?? baseURL;

  // The project endpoint is rebuilt per call (cheap) so escaped async callbacks
  // never close over a stale base/username/projectName.
  const makeEndpoint = (): ProjectEndpoint => ({
    base: getBaseURL(),
    username,
    projectName,
  });
  const project = { path: projectApiPath(makeEndpoint()), username, projectName };

  // Mount guard for post-await setState, mirroring the class's `unmounted` flag.
  // Cleared in the effect cleanup so a load that already left the macrotask queue
  // (the timer drained before unmount) short-circuits instead of setState-ing on
  // an unmounted tree.
  const mounted = React.useRef(false);

  // Refreshed every render so the load continuation (an escaped async callback)
  // compares against the CURRENT host identity, not the one captured when the
  // attempt was issued -- the session can be re-minted while a load is in flight.
  const latestAuth = React.useRef(authenticatedUserId);
  latestAuth.current = authenticatedUserId;

  // The identity the most recent load attempt was ISSUED under. Comparing it
  // with latestAuth is what bounds the auth recovery: a failed attempt only
  // re-fires when the identity has changed since it was issued, so each
  // identity change retries at most once and a genuinely-forbidden project
  // settles instead of looping.
  const loadAttemptAuth = React.useRef(authenticatedUserId);

  // Serializes load attempts: an identity change that lands while an attempt is
  // in flight must not race a second request -- the in-flight attempt's
  // completion re-checks the identity and owns the retry decision.
  const loadInFlight = React.useRef(false);

  // Issue one load attempt. On an auth-shaped failure, retry immediately if the
  // identity changed while the attempt was in flight (skipping the failure
  // commit keeps the loading placeholder up instead of flashing the error box);
  // otherwise commit the failure and leave any later retry to the
  // identity-change effect below.
  const runLoad = async (): Promise<void> => {
    loadAttemptAuth.current = latestAuth.current;
    loadInFlight.current = true;
    // Left a moment ago, it may still be on its way to the server.
    await whenClosed(project.path);
    if (!mounted.current) {
      return;
    }
    const work = readOnlyMode ? undefined : takeBack(project.path)?.work;
    if (work !== undefined) {
      loadInFlight.current = false;
      saver.current = new ProjectSaver(makeEndpoint(), { ...work.serverCopy, inDoubt: true });
      setTakenBack(true);
      setProjectBinary(work.data);
      setProjectVersion(work.version);
      return;
    }
    const result = await loadProject(makeEndpoint());
    loadInFlight.current = false;
    if (!mounted.current) {
      return;
    }
    if (result.kind === 'loaded') {
      saver.current = new ProjectSaver(makeEndpoint(), { stored: result.projectBinary, inDoubt: false });
      setProjectBinary(result.projectBinary);
      setProjectVersion(result.projectVersion);
      setLoadFailure(undefined);
      return;
    }
    if (result.reason === 'unauthorized' && loadAttemptAuth.current !== latestAuth.current) {
      void runLoad();
      return;
    }
    setLoadFailure({ reason: result.reason, message: result.message });
  };

  // Kick off the project load, deferred a macrotask exactly as the class's
  // componentDidMount setTimeout(0) was. The deferral is what makes the request
  // fire ONCE under React 18+ StrictMode: StrictMode drives the committed
  // component through mount -> unmount -> mount, so this becomes
  // schedule -> cancel (cleanup clearTimeout) -> schedule -- the throwaway first
  // mount's timer never fires loadProject(), and only the live mount's does.
  // (A plain `void loadProject()` in the effect body would fire the fetch on the
  // first mount before the cleanup can cancel it, issuing two network requests.)
  React.useEffect(() => {
    mounted.current = true;

    const timer = setTimeout(() => {
      void runLoad();
    });

    return () => {
      mounted.current = false;
      clearTimeout(timer);
    };
    // Empty deps: the load runs once per committed mount. username/projectName/
    // baseURL are captured via makeEndpoint at call time; a host that swaps them
    // remounts via the App route, not an in-place rerender.
  }, []);

  // Retry a previously-unauthorized load when the host's auth identity changes
  // (issue #933). Mount safety -- including StrictMode's doubled mount-effect
  // runs -- comes from the unauthorized-failure guard below, not from
  // change-gating: when any mount pass of this effect runs, the initial load is
  // still a scheduled macrotask (or was cancelled by the StrictMode cleanup),
  // so `loadFailure` is necessarily undefined and the pass is a no-op. The
  // retry LOOP bound likewise lives in runLoad's completion stamp check
  // (attempt identity vs current identity), not here. The prev-value ref and
  // the loadAttemptAuth equality check below are defensive redundancy on top of
  // those mechanisms, kept per the repo's "fire on change, not on mount" effect
  // pattern (docs/dev/typescript.md).
  const prevAuth = React.useRef(authenticatedUserId);
  React.useEffect(() => {
    if (prevAuth.current === authenticatedUserId) {
      return;
    }
    prevAuth.current = authenticatedUserId;
    if (projectBinary !== undefined) {
      // Already loaded; an identity change must not disturb the open editor.
      return;
    }
    if (loadInFlight.current) {
      // The in-flight attempt's completion re-checks the identity itself.
      return;
    }
    if (loadFailure?.reason !== 'unauthorized') {
      // Nothing has failed (initial load still pending or not yet issued) or
      // the failure is not auth-shaped (e.g. 404) -- signing in cannot fix
      // those. This is also what makes the mount runs of this effect no-ops.
      return;
    }
    if (loadAttemptAuth.current === authenticatedUserId) {
      // Redundant with runLoad's stamp check; kept as defense in depth.
      return;
    }
    void runLoad();
  }, [authenticatedUserId]);

  const handleSave = async (contents: ProtobufProjectData, currVersion: number): Promise<number | undefined> => {
    if (readOnlyMode) return undefined;
    const sent = { data: contents.data, version: currVersion };

    if (staleVersion.current === currVersion) {
      // A known-stale version: re-POSTing would just 409 again (see the
      // staleVersion comment above). The conflict banner is already up; keep
      // the editor's in-memory work intact and skip the request.
      failed.current = { reason: 'conflict', ...sent };
      return undefined;
    }

    // There is an Editor to save only once the project is loaded.
    const result = await saver.current!.save(contents, currVersion);
    if (result.kind === 'error') {
      if (result.reason === 'conflict') {
        staleVersion.current = currVersion;
      }
      failed.current = { reason: result.reason, ...sent };
      setSaveFailure({ reason: result.reason, message: result.message });
      return undefined;
    }
    failed.current = undefined;
    staleVersion.current = undefined;
    setSaveFailure(undefined);
    setProjectVersion(result.version);
    return result.version;
  };

  const handleUnsaved = (unsaved: boolean): void => setUnsaved(project, unsaved);

  // Left, the project is saved while the person goes on elsewhere.
  const handleClose = (closed: Promise<boolean>): void => {
    const end = async (): Promise<KeptProject | undefined> => {
      if (await closed) {
        return undefined;
      }
      if (failed.current === undefined) {
        return { ...project, reason: 'other' };
      }
      const { reason, data, version } = failed.current;
      return { ...project, reason, work: { data, version, serverCopy: saver.current!.serverCopy } };
    };
    projectLeft(project, end());
  };

  const handleReload = (): void => {
    discard(project.path);
    core.reloadPage();
  };

  const handleDelete = async (): Promise<void> => {
    if (readOnlyMode) return;

    // deleteProject throws on failure so the in-editor confirmation dialog (which
    // stays open for a retry) can surface the message; once a project loads,
    // loadFailure is no longer rendered. On success it returns the home URL.
    const homeUrl = await core.deleteProject(makeEndpoint());
    discard(project.path);
    // Full navigation back to the project list so it refetches without the
    // just-deleted project. Routed through the core namespace so it is mockable.
    core.redirectToHome(homeUrl);
  };

  // Version 0 is a legitimate project version (legacy rows predate server
  // version stamping and carry the proto3 default), so the loaded-gate must
  // distinguish "not yet loaded" (the -1 initial state) from 0 -- a falsy
  // check left version-0 projects on the loading spinner forever (issue #960).
  if (!projectBinary || projectVersion < 0) {
    // A load failure used to render bare, unstyled error text; the in-flight
    // state used to be a blank <div/>. Both now render a styled, centered
    // surface. In embedded mode it fills the embed element (no fixed-viewport
    // overlay) so a slow or failed embedded model never covers the host page --
    // mirroring the success branch, which also drops the full-viewport `.bg`
    // when embedded.
    const placeholderClass = embedded ? styles.centerEmbedded : styles.center;
    if (loadFailure) {
      return (
        <div className={placeholderClass}>
          <div className={styles.errorBox} role="alert">
            <p className={styles.errorTitle}>We couldn&apos;t open this model</p>
            <p className={styles.errorMessage}>{loadFailure.message}</p>
            <Button variant="contained" color="primary" onClick={() => window.location.reload()}>
              Reload
            </Button>
          </div>
        </div>
      );
    }
    return (
      <div className={placeholderClass}>
        <CircularProgress label="Loading model" />
      </div>
    );
  }

  // The persistent save-failure banner (issue #928). It floats over the top of
  // the canvas without blocking editing, and it is deliberately NOT dismissible:
  // while saves are failing the honest state is "your work is not being saved",
  // and only a subsequent successful save (or the reload recovery) clears it.
  // The Editor's own toast list is transient and Editor-internal, so the shell
  // owns this surface.
  const getSaveFailureBanner = (): React.ReactNode => {
    if (!saveFailure) {
      return undefined;
    }

    let title: string;
    let body: string;
    let action: React.ReactNode;
    switch (saveFailure.reason) {
      case 'conflict':
        title = 'This project changed somewhere else';
        body =
          'A newer version of this project exists, usually from an edit in another tab or window. ' +
          "You can keep editing here, but new changes won't be saved. " +
          'Reloading picks up the latest version and discards your unsaved changes in this window.';
        // Reload discards local work, so it is styled as a destructive choice,
        // not the primary happy path; "keep editing" is simply not clicking.
        action = (
          <Button variant="outlined" color="error" size="small" onClick={handleReload}>
            Reload and discard my changes
          </Button>
        );
        break;
      case 'unauthorized':
        title = 'Your session expired';
        body =
          "Your work is still here, but it can't be saved until you sign in again. " +
          'Sign in from a new tab so this window keeps your changes, then make any edit to save.';
        action = (
          <Button
            variant="contained"
            color="primary"
            size="small"
            onClick={() => core.openSignInPage(`${getBaseURL()}/`)}
          >
            Sign in in a new tab
          </Button>
        );
        break;
      case 'too-large':
        title = 'This project is too large to save';
        body =
          "Your changes are still here, but they won't be saved while the project is this large. " +
          'To keep a copy, choose Download model in the menu.';
        action = undefined;
        break;
      case 'lost':
        title = 'No connection to the server';
        body = "Your latest changes may not be saved. We'll try again as you keep editing.";
        action = undefined;
        break;
      default:
        title = 'Changes not saved';
        body = "We couldn't save your latest changes. We'll try again as you keep editing.";
        action = undefined;
    }

    return (
      <div className={styles.saveBanner} role="alert">
        <p className={styles.saveBannerTitle}>{title}</p>
        <p className={styles.saveBannerBody}>{body}</p>
        {saveFailure.reason === 'other' ? <p className={styles.saveBannerDetail}>{saveFailure.message}</p> : undefined}
        {action ? <div className={styles.saveBannerActions}>{action}</div> : undefined}
      </div>
    );
  };

  // Embedded hosts get a positioned (but otherwise layout-neutral) wrapper so
  // the absolutely-positioned save banner anchors to the embed element instead
  // of escaping to the page, mirroring the .centerEmbedded rationale.
  const classNames = embedded ? styles.embedHost : styles.bg;

  return (
    <div className={classNames}>
      <ErrorBoundary resetKey={`${username}/${projectName}`} context={{ project: `${username}/${projectName}` }}>
        <Editor
          inputFormat="protobuf"
          initialProjectBinary={projectBinary}
          initialProjectVersion={projectVersion}
          name={projectName}
          embedded={embedded}
          initialProjectUnsaved={takenBack}
          onSave={handleSave}
          onUnsaved={readOnlyMode ? undefined : handleUnsaved}
          onClose={readOnlyMode ? undefined : handleClose}
          onReload={handleReload}
          onDeleteProject={readOnlyMode ? undefined : handleDelete}
          readOnlyMode={readOnlyMode}
          moduleCreationEnabled={moduleCreationEnabled}
          newDiagramEditor={newDiagramEditor}
          onNewDiagramEditorChange={handleNewDiagramEditorChange}
        />
      </ErrorBoundary>
      {getSaveFailureBanner()}
    </div>
  );
}
