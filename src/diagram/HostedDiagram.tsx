// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';

import { ErrorBoundary } from './ErrorBoundary';
import { loadProject, type LoadResult } from './hosted-web-editor-core';
import { ProjectLoading } from './ProjectLoading';
import { StaticDiagram } from './StaticDiagram';

import styles from './HostedDiagram.module.css';

interface HostedDiagramProps {
  username: string;
  projectName: string;
  baseURL: string;
}

/**
 * The diagram of a project on the server, as a still picture in someone else's
 * page. That page loads whatever this imports, so nothing here may import the
 * Editor. Loads its project once: another one is another mount.
 */
export function HostedDiagram({ username, projectName, baseURL }: HostedDiagramProps): React.ReactElement {
  const [result, setResult] = React.useState<LoadResult | undefined>(undefined);
  React.useEffect(() => {
    let gone = false;
    void loadProject({ base: baseURL, username, projectName }).then((loaded) => {
      if (!gone) {
        setResult(loaded);
      }
    });
    return () => {
      gone = true;
    };
  }, []);

  if (result?.kind !== 'loaded') {
    return <ProjectLoading className={styles.loading} failure={result?.message} />;
  }
  return (
    <ErrorBoundary context={{ project: `${username}/${projectName}` }}>
      <div className={styles.embed}>
        <StaticDiagram project={result.projectBinary} />
      </div>
    </ErrorBoundary>
  );
}
