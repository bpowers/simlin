// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';
import clsx from 'clsx';

import { fromUint8Array } from '@simlin/core/base64';

import {
  Accordion,
  AccordionDetails,
  AccordionSummary,
  Button,
  Checkbox,
  FormControlLabel,
  InputAdornment,
  TextField,
  ExpandMoreIcon,
} from '@simlin/diagram';

import { Project } from './Project';
import { User } from './User';
import { projectFromJson } from '@simlin/core/datamodel';
import { Project as EngineProject } from '@simlin/engine';
import type { JsonProject } from '@simlin/engine';

import styles from './NewProject.module.css';
import typography from './typography.module.css';

interface NewProjectProps {
  user: User;
  onProjectCreated: (project: Project) => void;
}

// What came of reading a model file: a project, or why there is none.
type Read = { kind: 'read'; projectPB: Uint8Array } | { kind: 'not read'; problem: string };

const readFile = (file: Blob): Promise<string> => {
  const reader = new FileReader();

  return new Promise((resolve, reject) => {
    reader.onerror = (err) => {
      reader.abort();
      reject(new DOMException(`Problem parsing input file: ${err.type}`));
    };

    reader.onload = () => {
      resolve(reader.result as string);
    };
    reader.readAsText(file);
  });
};

// Why the server did not create the project. The body is best-effort: a proxy, the
// body parser, or a server that failed answers with a page and not JSON.
const createFailure = async (response: Response): Promise<string> => {
  try {
    const body = (await response.json()) as { error?: unknown };
    if (typeof body?.error === 'string' && body.error !== '') {
      return body.error;
    }
  } catch {
    // no reason given
  }
  return response.status === 413
    ? 'this project is too large to save'
    : `We couldn't create your project (HTTP ${response.status}). Please try again.`;
};

const readModel = async (file: File): Promise<Read> => {
  let engineProject: EngineProject;
  try {
    const contents = await readFile(file);
    if (/\.mdl$/i.test(file.name)) {
      engineProject = await EngineProject.openVensim(contents);
    } else {
      engineProject = await EngineProject.open(contents);
    }
  } catch (e) {
    // The engine never produced a handle, so there's nothing to dispose.
    return { kind: 'not read', problem: `That model couldn't be imported: ${e}` };
  }

  // Wrap every code path that uses `engineProject` in try/finally so the
  // underlying WASM project handle is released even if serialization or
  // JSON conversion throws. Mirrors the discipline in src/server/render.ts
  // and src/server/project-creation.ts.
  try {
    const projectPB = await engineProject.serializeProtobuf();
    const json = JSON.parse(await engineProject.serializeJson()) as JsonProject;
    const activeProject = projectFromJson(json);
    const views = activeProject.models.get('main')?.views;
    if (!views || views.length === 0) {
      return {
        kind: 'not read',
        problem: `That model has no diagram to import yet. Open it in its original tool, add a view, and try again.`,
      };
    }
    return { kind: 'read', projectPB };
  } catch (e) {
    return { kind: 'not read', problem: `That model couldn't be imported: ${e}` };
  } finally {
    await engineProject.dispose();
  }
};

export function NewProject(props: NewProjectProps): React.JSX.Element {
  const [projectNameField, setProjectNameField] = React.useState('');
  const [descriptionField, setDescriptionField] = React.useState('');
  const [errorMsg, setErrorMsg] = React.useState<string | undefined>(undefined);
  // Controlled from the start (false, not undefined) so the Radix checkbox never
  // flips from uncontrolled to controlled on first toggle.
  const [isPublic, setIsPublic] = React.useState<boolean>(false);

  // The file to import, from when it is chosen: a large one takes a while to
  // read, in which Create can be pressed. One that cannot be read is let go of.
  const chosen = React.useRef<Promise<Read>>(undefined);

  // setProjectName(), which waits for the file and the server, reads the
  // freshest form values and the onProjectCreated callback through this ref, so
  // it observes current values rather than those captured when it was kicked off.
  const latest = React.useRef<{
    projectNameField: string;
    descriptionField: string;
    isPublic: boolean;
    onProjectCreated: (project: Project) => void;
  }>(
    undefined as unknown as {
      projectNameField: string;
      descriptionField: string;
      isPublic: boolean;
      onProjectCreated: (project: Project) => void;
    },
  );
  latest.current = {
    projectNameField,
    descriptionField,
    isPublic,
    onProjectCreated: props.onProjectCreated,
  };

  const handleProjectNameChanged = (event: React.ChangeEvent<HTMLInputElement>): void => {
    setProjectNameField(event.target.value);
  };

  const handleDescriptionChanged = (event: React.ChangeEvent<HTMLInputElement>): void => {
    setDescriptionField(event.target.value);
  };

  const setProjectName = async (): Promise<void> => {
    const read = await chosen.current;
    if (read?.kind === 'not read') {
      // Create was pressed before that was known; uploadModel says it.
      return;
    }
    const bodyContents: {
      projectName: string;
      description: string;
      projectPB?: string;
      isPublic?: boolean;
    } = {
      projectName: latest.current.projectNameField,
      description: latest.current.descriptionField,
    };
    if (read) {
      bodyContents.projectPB = fromUint8Array(read.projectPB);
    }
    if (latest.current.isPublic) {
      bodyContents.isPublic = true;
    }
    const response = await fetch('/api/projects', {
      credentials: 'same-origin',
      method: 'POST',
      cache: 'no-cache',
      headers: {
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(bodyContents),
    });

    const status = response.status;
    if (!(status >= 200 && status < 400)) {
      setErrorMsg(await createFailure(response));
      return;
    }

    const project = (await response.json()) as Project;
    latest.current.onProjectCreated(project);
  };

  const handleClose = (): void => {
    if (latest.current.projectNameField === '') {
      setErrorMsg('Please give your project a non-empty name');
    } else {
      void setProjectName();
    }
  };

  const handleKeyPress = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      handleClose();
    }
  };

  const handlePublicChecked = (checked: boolean): void => {
    setIsPublic(checked);
  };

  const uploadModel = async (event: React.ChangeEvent<HTMLInputElement>): Promise<void> => {
    const file = event.target.files?.[0];
    if (!file) {
      return;
    }
    const reading = readModel(file);
    chosen.current = reading;
    const read = await reading;
    // Another may have been chosen since.
    if (chosen.current === reading) {
      setErrorMsg(read.kind === 'read' ? undefined : read.problem);
      chosen.current = read.kind === 'read' ? reading : undefined;
    }
  };

  const warningText = errorMsg || '';
  return (
    <div>
      <h2 className={typography.heading2}>Create a project</h2>
      <p className={clsx(typography.subtitle1, styles.subtitle)}>
        A project holds models and data, along with simulation results.
      </p>
      <div className={styles.formStack}>
        <TextField
          onChange={handleProjectNameChanged}
          autoFocus
          id="projectName"
          label="Project Name"
          type="text"
          error={errorMsg !== undefined}
          // The error text renders in the shared warning line below the form
          // (not as field helperText), so the association is wired explicitly.
          inputProps={errorMsg !== undefined ? { 'aria-describedby': 'new-project-error' } : undefined}
          onKeyPress={handleKeyPress}
          fullWidth
          InputProps={{
            startAdornment: <InputAdornment position="start">{props.user.id}/</InputAdornment>,
          }}
        />
        <TextField
          onChange={handleDescriptionChanged}
          id="description"
          label="Project Description"
          type="text"
          onKeyPress={handleKeyPress}
          fullWidth
        />

        <Accordion>
          <AccordionSummary expandIcon={<ExpandMoreIcon />}>
            <div>
              <span>Advanced</span>
            </div>
          </AccordionSummary>
          <AccordionDetails>
            <form>
              <div className={styles.advancedGrid}>
                <div className={styles.gridCol8}>
                  <span>Use existing model</span>
                </div>
                <div className={styles.gridCol4}>
                  <Button variant="contained" className="NewProject-upload-button" color="secondary" component="label">
                    Select
                    <input
                      style={{ display: 'none' }}
                      accept=".stmx,.itmx,.xmile,.mdl"
                      id="xmile-model-file"
                      type="file"
                      onChange={uploadModel}
                    />
                  </Button>
                </div>
                <div className={styles.gridCol12}>
                  <FormControlLabel
                    control={<Checkbox checked={isPublic} onChange={handlePublicChecked} />}
                    label="Publicly accessible"
                  />
                </div>
              </div>
            </form>
          </AccordionDetails>
        </Accordion>

        {/* Always-rendered live region (nbsp when empty): a failed import or
            create populates it, and aria-live announces the change since focus
            stays wherever the user left it. The id is the aria-describedby
            target of the Project Name field above. */}
        <p id="new-project-error" aria-live="polite" className={clsx(typography.subtitle2, styles.warning)}>
          <b>{warningText || '\xa0'}</b>
        </p>
        <div className={styles.actions}>
          <Button onClick={handleClose} color="primary" variant="contained">
            Create
          </Button>
        </div>
      </div>
    </div>
  );
}
