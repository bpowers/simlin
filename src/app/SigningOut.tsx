// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import Button from '@simlin/diagram/components/Button';
import {
  Dialog,
  DialogActions,
  DialogContent,
  DialogContentText,
  DialogTitle,
} from '@simlin/diagram/components/Dialog';
import { discard, notSaved, subscribe } from '@simlin/diagram/unsaved-projects';

/** How long signing out waits for a save before it asks. */
export const PatienceMs = 5000;

/**
 * Signs out once the projects that were left are saved, which needs the
 * session, and says that it waits for that. When one cannot be saved, or it
 * takes long, it asks what to do; a save that ends well meanwhile answers it.
 */
export function SigningOut(props: { onSignOut: () => void; onStay: () => void }): React.JSX.Element | null {
  const { saving, kept } = React.useSyncExternalStore(subscribe, notSaved);
  const [late, setLate] = React.useState(false);
  React.useEffect(() => {
    const timer = setTimeout(() => setLate(true), PatienceMs);
    return () => clearTimeout(timer);
  }, []);

  const projects = [...saving, ...kept.filter(({ work }) => work !== undefined)];
  const done = projects.length === 0;
  React.useEffect(() => {
    if (done) {
      props.onSignOut();
    }
  }, [done]);
  if (done) {
    return null;
  }

  const names = projects.map(({ projectName }) => projectName).join(', ');
  const asks = late || saving.length === 0;
  const signOut = (): void => projects.forEach(({ path }) => discard(path));
  return (
    <Dialog open onClose={props.onStay} aria-labelledby="signing-out-title">
      <DialogTitle id="signing-out-title">
        {asks ? 'Sign out without your last changes?' : 'Saving your last changes'}
      </DialogTitle>
      <DialogContent>
        <DialogContentText>
          {asks
            ? `Your last changes to ${names} ${saving.length > 0 ? 'are not saved yet' : 'could not be saved'}. They are lost if you sign out now.`
            : `You are signed out as soon as your last changes to ${names} are saved.`}
        </DialogContentText>
      </DialogContent>
      <DialogActions>
        {asks ? (
          <Button color="error" onClick={signOut}>
            Sign out without them
          </Button>
        ) : null}
        <Button color="primary" onClick={props.onStay}>
          Stay signed in
        </Button>
      </DialogActions>
    </Dialog>
  );
}
