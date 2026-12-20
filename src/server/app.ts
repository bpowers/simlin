// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as fs from 'fs';
import * as path from 'path';
import { IncomingMessage, ServerResponse } from 'http';

import * as admin from 'firebase-admin';
import cors from 'cors';
import express from 'express';
import helmet from 'helmet';
import { isReady } from '@simlin/engine';
import { seshcookie } from './seshcookie/seshcookie';

import { apiRouter } from './api';
import { defined } from '@simlin/core/common';
import { Application } from './application';
import { authn } from './authn';
import authz from './authz';
import { favicon } from './favicon';
import { healthz } from './healthz';
import { validateRuntimeConfig } from './config-validation';
import * as logger from './logger';
import { createDatabase } from './models/db';
import { redirectToHttps } from './redirect-to-https';
import { requestLogger } from './request-logger';
import { createProjectRouteHandler } from './route-handlers';
import { initializeServerDependencies } from './server-init';
import { getStaticDirectory, validateStaticDirectory } from './static-config';
import { forgetUnparsedBody } from './unparsed-body';

// redefinition from Helmet, as they don't export it
interface ContentSecurityPolicyDirectiveValueFunction {
  (req: IncomingMessage, res: ServerResponse): string;
}

// redefinition from Helmet, as they don't export it
type ContentSecurityPolicyDirectiveValue = string | ContentSecurityPolicyDirectiveValueFunction;

// redefinition from Helmet, as they don't export it
interface ContentSecurityPolicyDirectives {
  [directiveName: string]: Iterable<ContentSecurityPolicyDirectiveValue>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

export async function createApp(): Promise<App> {
  const app = new App();
  await app.setup();

  return app;
}

class App {
  private readonly app: Application;
  private readonly authn: admin.auth.Auth;

  constructor() {
    this.app = express() as unknown as Application;

    // initialize firebase
    admin.initializeApp();
    this.authn = admin.auth();
  }

  listen(): void {
    const port = this.app.get('port') as number;
    const server = this.app.listen(port);

    server.on('listening', () => {
      logger.info(`model-service started on http://${this.app.get('host')}:${port}`);
    });
  }

  private loadConfig(): void {
    const setConfig = (filename: string): void => {
      const contents = fs.readFileSync(filename).toString();
      const config = JSON.parse(contents);
      for (let [key, value] of Object.entries(config)) {
        // FML
        if (key === 'port' && value === 'PORT' && process.env.PORT) {
          value = process.env.PORT;
        }
        this.app.set(key, value);
      }
    };
    setConfig('./config/default.json');
    if (process.env.NODE_ENV === 'production') {
      setConfig('./config/production.json');
    }
    // dump all environment variables into our app settings.  enable
    // nested keys with '__', like 'authentication__seshcookie__key'.
    for (const [key, value] of Object.entries(process.env)) {
      if (key.startsWith('npm')) {
        continue;
      }
      let path: string[] = key.split('__');
      if (path.length === 1) {
        this.app.set(key, value);
      } else {
        let component = defined(path[0]);
        path = path.slice(1);
        let obj: unknown = this.app.get(component);
        while (isRecord(obj) && path.length > 1) {
          component = defined(path[0]);
          path = path.slice(1);
          obj = obj[component];
        }
        if (isRecord(obj)) {
          obj[defined(path[0])] = value;
        }
      }
    }
    validateRuntimeConfig(process.env.NODE_ENV, this.app.get('authentication'));
  }

  async setup(): Promise<void> {
    const oneYearInSeconds = 365 * 24 * 60 * 60;

    this.loadConfig();

    // Initialize WASM module early to fail fast if it's missing
    await initializeServerDependencies();

    this.app.db = await createDatabase({
      backend: 'firestore',
    });

    // The health route comes first: uptime checks poll it constantly, so keep
    // it out of the request log and outside the session/auth middleware.
    // (GAE's edge 301s plain-http before Express ever sees it, so sitting
    // ahead of redirectToHttps only matters when running off-GAE.)
    // The path is /api/healthz, NOT /healthz: the bare /healthz path is a
    // reserved path that Google's Front End intercepts on App Engine (it
    // serves its own 404 and the request never reaches the app).
    // Because initializeServerDependencies() above throws on preload
    // failure -- aborting boot before this route mounts -- a broken WASM
    // preload surfaces as an instance that never listens (connection
    // failure / GAE 5xx), not as a 503 here; the isReady() probe is
    // cheap defense-in-depth, not the expected failure signal.
    this.app.get('/api/healthz', healthz(isReady));

    // put the redirect before the request logger to remove noise
    this.app.use(redirectToHttps);
    this.app.use(requestLogger);
    this.app.use(seshcookie(this.app.get('authentication').seshcookie));

    // etags don't work well on Google App Engine, and we don't have
    // the type of content that is really amenable to etags anyway.
    this.app.set('etag', false);

    // Determine static directory based on environment and available files
    const staticDir = getStaticDirectory();
    validateStaticDirectory(staticDir);

    const indexHtml = fs.readFileSync(path.join(staticDir, 'index.html')).toString('utf-8');
    const metaTagContentsMatch = indexHtml.match(/http-equiv="Content-Security-Policy"[^>]+/g);
    const additionalScriptSrcs: string[] = [];
    if (metaTagContentsMatch && metaTagContentsMatch.length > 0) {
      const metaTagContents: string = metaTagContentsMatch[0];
      const shasMatch = metaTagContents.match(/sha[^']+/g);
      if (shasMatch) {
        for (const sha of shasMatch) {
          additionalScriptSrcs.push(`'${sha}'`);
        }
      }
    }

    // copy of the default from helmet, with font + style changed from 'https:' to specific google font hosts
    const directives: ContentSecurityPolicyDirectives = {
      'default-src': ["'self'"],
      'frame-src': ["'self'", 'https://simlin.firebaseapp.com', 'https://auth.simlin.com'],
      'base-uri': ["'self'"],
      'block-all-mixed-content': [],
      'connect-src': [
        "'self'",
        'https://www.googleapis.com',
        'https://securetoken.googleapis.com',
        'https://identitytoolkit.googleapis.com',
      ],
      'font-src': ["'self'", 'data:', 'https://fonts.gstatic.com'],
      'frame-ancestors': ["'self'"],
      'img-src': ["'self'", 'data:', 'blob:', 'https://*.googleusercontent.com', 'https://www.gstatic.com'],
      'object-src': ["'none'"],
      // FIXME: unsafe-eval is necessary for wasm in Chrome for now until
      //   https://bugs.chromium.org/p/chromium/issues/detail?id=961485
      'script-src': ["'self'", 'blob:', "'unsafe-eval'", 'https://apis.google.com'].concat(additionalScriptSrcs),
      'script-src-attr': ["'none'"],
      'style-src': ["'self'", 'https://fonts.googleapis.com', "'unsafe-inline'"],
      'upgrade-insecure-requests': [],
    };

    this.app.use(
      helmet({
        contentSecurityPolicy: {
          directives,
        },
        hsts: {
          maxAge: oneYearInSeconds,
          includeSubDomains: true,
          preload: true,
        },
      }),
    );
    this.app.use(
      cors({
        methods: ['GET'],
        allowedHeaders: ['Content-Type', 'Accept', 'User-Agent', 'Connection', 'If-None-Match'],
      }),
    );

    // support both JSON and x-url-encoded POST bodies (express 5 ships
    // these built in; they are the same body-parser implementation)
    this.app.use(
      express.json({
        limit: '10mb',
      }),
    );
    this.app.use(
      express.urlencoded({
        limit: '10mb',
        extended: false,
      }),
    );
    this.app.use(forgetUnparsedBody);

    this.app.use(favicon(path.join(staticDir, 'favicon.ico')));

    authn(this.app, this.authn);

    // authenticated:
    // /api is for API requests
    // all others should serve index.js if user is authorized
    this.app.use('/api', authz, apiRouter(this.app));

    const staticHandler = express.static(staticDir, {
      // this doesn't seem to work on Google App Engine - always says
      // Tue, 01 Jan 1980 00:00:01 GMT, so disable it
      lastModified: false,
    });

    this.app.get('/:username/:projectName', createProjectRouteHandler({ db: this.app.db }), staticHandler);

    // Configure a middleware for 404s and the error handler
    // this.app.use(express.notFound());
    // this.app.use(express.errorHandler({ logger }));

    // unauthenticated:
    // /static for CSS, JS, etc
    // /, /login serve index.js
    this.app.use(staticHandler);

    if (!this.app.db) {
      throw new Error('expected DB to be initialized');
    }
  }
}
