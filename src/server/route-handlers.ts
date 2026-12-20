// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { NextFunction, Request, Response } from 'express';
import * as logger from './logger';

import { getAuthenticatedUser, isResourceOwner } from './auth-helpers';

/**
 * Interface for the project database operations needed by the route handler.
 */
export interface ProjectDb {
  findOne(id: string): Promise<ProjectRecord | undefined>;
}

/**
 * Interface representing a project record from the database.
 */
export interface ProjectRecord {
  getId(): string;
  getOwnerId(): string;
  getIsPublic(): boolean;
  getFileId(): string | undefined;
  getOriginalFileId(): string;
}

export interface ProjectRouteHandlerDeps {
  db: { project: ProjectDb };
}

/**
 * Database operations needed to clean up a project's cached preview PNG.
 */
export interface DeletablePreviewDb {
  deleteOne(id: string): Promise<void>;
}

export interface DeleteProjectHandlerDeps {
  db: {
    project: ProjectDb;
    preview: DeletablePreviewDb;
    deleteProjectAndFiles(id: string, namedFileIds: readonly string[]): Promise<void>;
  };
}

export interface OriginalFileHandlerDeps {
  db: {
    project: ProjectDb;
    file: { findOne(id: string): Promise<{ getOriginal_asU8(): Uint8Array } | undefined> };
  };
}

/**
 * Create the route handler for /:username/:projectName
 *
 * This handler:
 * 1. Looks up the project by username/projectName
 * 2. Returns 404 if project not found
 * 3. Redirects to /?project=... for public projects
 * 4. For private projects:
 *    - Redirects unauthenticated users to /
 *    - Redirects non-owners to /
 *    - Serves index.html for authenticated owners
 */
export function createProjectRouteHandler(deps: ProjectRouteHandlerDeps) {
  return async (req: Request, res: Response, next: NextFunction): Promise<void> => {
    const username = req.params.username as string;
    const projectName = req.params.projectName as string;
    const projectId = `${username}/${projectName}`;
    const project = await deps.db.project.findOne(projectId);

    if (!project) {
      res.status(404).json({});
      return;
    }

    if (project.getIsPublic()) {
      res.redirect(encodeURI(`/?project=${project.getId()}`));
      return;
    }

    // Private project - check authentication BEFORE accessing session data
    const authUser = getAuthenticatedUser(req);

    if (!authUser) {
      logger.debug(`Unauthenticated access to private project ${projectId}, redirecting`);
      res.redirect('/');
      return;
    }

    // Check if authenticated user owns this project
    if (!isResourceOwner(authUser, project.getOwnerId())) {
      // User doesn't own this private project - redirect to home
      res.redirect('/');
      return;
    }

    // Validate path matches expected format
    const expectedPath = `/${username}/${projectName}`;
    if (req.path !== expectedPath && req.path !== `${expectedPath}/`) {
      res.status(404).json({});
      return;
    }

    // Verify project has a file (shouldn't happen but defensive check)
    if (!project.getFileId()) {
      logger.error(`Project ${projectId} exists but has no file`);
      res.status(404).json({});
      return;
    }

    // Serve the app for the authenticated owner
    req.url = '/index.html';
    res.set('Cache-Control', 'no-store');
    res.set('Max-Age', '0');
    next();
  };
}

/**
 * The project that a request names, for a route that is its owner's alone.
 * Anyone else is answered here, and gets undefined.
 *
 * Ownership is checked twice: once against the URL username before any DB
 * lookup -- so a logged-in user can't probe whether another user's private
 * project exists via the 404-vs-401 distinction -- and again against the stored
 * record's ownerId as defense in depth.
 */
async function findOwnProject(projects: ProjectDb, req: Request, res: Response): Promise<ProjectRecord | undefined> {
  const authUser = getAuthenticatedUser(req);
  const username = req.params.username as string;
  if (authUser?.userId !== username) {
    res.status(401).json({ error: 'unauthorized' });
    return undefined;
  }

  const project = await projects.findOne(`${username}/${req.params.projectName as string}`);
  if (!project) {
    res.status(404).json({});
    return undefined;
  }

  if (!isResourceOwner(authUser, project.getOwnerId())) {
    res.status(401).json({ error: 'unauthorized' });
    return undefined;
  }
  return project;
}

/**
 * Create the route handler for DELETE /api/projects/:username/:projectName.
 *
 * Permanently deletes the project (no soft-delete / undo), which only its owner
 * may. Stored model contents, and the file it was imported from, are deleted
 * with it; the cached preview PNG is removed on a best-effort basis.
 */
export function createDeleteProjectHandler(deps: DeleteProjectHandlerDeps) {
  return async (req: Request, res: Response): Promise<void> => {
    const project = await findOwnProject(deps.db.project, req, res);
    if (!project) {
      return;
    }
    const projectId = project.getId();

    try {
      const named = [project.getFileId(), project.getOriginalFileId()].filter((id): id is string => !!id);
      await deps.db.deleteProjectAndFiles(projectId, named);
    } catch (err) {
      logger.error(`unable to delete project ${projectId}: ${err}`);
      res.status(500).json({ error: 'unable to delete project' });
      return;
    }

    // A stale preview is harmless once the project doc is gone (the preview
    // route 404s without a project), so don't fail the request if it can't
    // be removed -- just leave it for any future GC.
    try {
      await deps.db.preview.deleteOne(projectId);
    } catch (err) {
      logger.warn(`unable to delete preview for ${projectId}: ${err}`);
    }

    res.status(200).json({});
  };
}

/**
 * Create the route handler for GET /api/projects/:username/:projectName/original:
 * the file that the project was imported from, as it was.
 *
 * It is the owner's alone, of a public project too: a file can hold comments and
 * pages that its owner never saw in Simlin, and does not know they would share.
 */
export function createOriginalFileHandler(deps: OriginalFileHandlerDeps) {
  return async (req: Request, res: Response): Promise<void> => {
    const project = await findOwnProject(deps.db.project, req, res);
    if (!project) {
      return;
    }
    const id = project.getOriginalFileId();
    const file = id ? await deps.db.file.findOne(id) : undefined;
    if (!file) {
      res.status(404).json({});
      return;
    }
    res.set({
      // Never a page of this site, whatever is in it.
      'Content-Type': 'text/plain; charset=utf-8',
      'Content-Disposition': 'attachment',
      // Another project can take the name.
      'Cache-Control': 'no-store',
    });
    res.status(200).send(Buffer.from(file.getOriginal_asU8()));
  };
}
