// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The built app, served with one signed-in user whose projects are kept here,
 * and a hold on its engine worker: edits can be made slow, or refused.
 */

import * as fs from 'node:fs';
import * as http from 'node:http';
import type { AddressInfo } from 'node:net';
import * as path from 'node:path';

import { expect, type Page } from '@playwright/test';

import type { ModelFile } from '@simlin/core/model-file';
import { Project, ready, type JsonModel, type JsonProject } from '@simlin/engine';

const TYPES: Readonly<Record<string, string>> = {
  '.css': 'text/css',
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
  '.woff2': 'font/woff2',
};
const USER = { id: 'me', displayName: 'Me', email: 'me@example.com', provider: 'local', photoUrl: '' };

/** What the page's engine worker does with the next edits; read in the page. */
interface WorkerHold {
  delay: number;
  refuse: number;
}
type HeldWindow = Window & { heldWorker: WorkerHold };

interface Kept {
  data: Uint8Array;
  version: number;
  /** The file it was imported from. */
  original?: ModelFile;
}

export class Site {
  private readonly projects = new Map<string, Kept>();
  saves = 0;
  /** A script that the engine's worker runs before its own. */
  beforeWorker = '';
  /** How long the engine is on its way to the page, in ms, each time it is asked for. */
  line = 0;

  private constructor(
    private readonly server: http.Server,
    readonly url: string,
    private readonly build: string,
  ) {}

  /** Serves the app, or the script that embeds a diagram in someone's page. */
  static async start(what: 'build' | 'build-component' = 'build'): Promise<Site> {
    const build = path.resolve(__dirname, '..', what);
    if (!fs.existsSync(path.join(build, 'index.html'))) {
      throw new Error(`missing ${build}; run \`pnpm build\` first`);
    }
    await ready();
    const server = http.createServer((request, response) => site.answer(request, response));
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    const site = new Site(server, `http://127.0.0.1:${(server.address() as AddressInfo).port}`, build);
    return site;
  }

  async stop(): Promise<void> {
    this.server.closeAllConnections();
    await new Promise((resolve) => this.server.close(resolve));
  }

  private answer(request: http.IncomingMessage, response: http.ServerResponse): void {
    const url = new URL(request.url!, this.url).pathname;
    const json = (value: unknown, status = 200): void => {
      response.writeHead(status, { 'content-type': 'application/json' });
      response.end(JSON.stringify(value));
    };
    if (url === '/api/user') {
      json(USER);
      return;
    }
    const body = (then: (sent: unknown) => void): void => {
      const parts: Buffer[] = [];
      request.on('data', (part: Buffer) => parts.push(part));
      request.on('end', () => then(JSON.parse(Buffer.concat(parts).toString())));
    };
    // What the server answers here, and that it gives the file as it got it, is
    // held to it in src/server/tests/api-original.test.ts.
    if (url === '/api/projects' && request.method === 'POST') {
      body((sent) => {
        const { projectName, projectPB, original } = sent as {
          projectName: string;
          projectPB: string;
          original?: ModelFile;
        };
        const name = projectName.replace(/\s/g, '-').toLowerCase();
        this.projects.set(name, { data: new Uint8Array(Buffer.from(projectPB, 'base64')), version: 1, original });
        json({ id: `me/${name}`, originalExtension: original?.extension ?? '' });
      });
      return;
    }
    const [, name, file] = /^\/api\/projects\/me\/([^/]+)(\/original)?$/.exec(url) ?? [];
    const project = this.projects.get(name ?? '');
    if (project !== undefined && file !== undefined) {
      response.writeHead(project.original ? 200 : 404, { 'content-type': 'text/plain; charset=utf-8' });
      response.end(project.original?.text);
      return;
    }
    if (project !== undefined) {
      if (request.method === 'GET') {
        json({
          pb: Buffer.from(project.data).toString('base64'),
          version: project.version,
          originalExtension: project.original?.extension ?? '',
        });
        return;
      }
      body((sent) => {
        const saved = sent as { currVersion: number; projectPB: string };
        // As the server does (src/server/api.ts): only over the version it has.
        if (saved.currVersion !== project.version) {
          json({ error: 'error saving model: changes based on old version. refresh page to reload' }, 409);
          return;
        }
        project.data = new Uint8Array(Buffer.from(saved.projectPB, 'base64'));
        project.version += 1;
        this.saves++;
        json({ version: project.version });
      });
      return;
    }
    const asset = path.join(this.build, path.extname(url) === '' ? 'index.html' : url);
    if (!asset.startsWith(this.build) || !fs.existsSync(asset)) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': TYPES[path.extname(asset)] ?? 'application/octet-stream' });
    if (request.headers['sec-fetch-dest'] === 'worker') {
      response.write(`{${this.beforeWorker}}\n`);
    }
    setTimeout(() => fs.createReadStream(asset).pipe(response), path.extname(url) === '.wasm' ? this.line : 0);
  }

  /** Keeps a project of one model under a name. */
  async keep(name: string, main: Partial<JsonModel>): Promise<void> {
    const model = { name: 'main', stocks: [], flows: [], auxiliaries: [], ...main };
    const project = await Project.openJson(
      JSON.stringify({ name, simSpecs: { startTime: 0, endTime: 10, dt: '1' }, models: [model] }),
    );
    this.projects.set(name, { data: await project.serializeProtobuf(), version: 1 });
    await project.dispose();
  }

  /** Keeps a model file of the repository under a name. */
  async keepFile(name: string, file: string): Promise<void> {
    const data = fs.readFileSync(path.resolve(__dirname, '..', '..', '..', file));
    const project = await (file.endsWith('.mdl') ? Project.openVensim(data) : Project.open(data));
    this.projects.set(name, { data: await project.serializeProtobuf(), version: 1 });
    await project.dispose();
  }

  /** The engine's own picture of a project's diagram, as it was last saved, and where its middle is. */
  async picture(name: string): Promise<{ svg: string; middle: { x: number; y: number } }> {
    const project = await Project.openProtobuf(this.projects.get(name)!.data);
    const [svg, { contentBounds }] = [await project.renderSvgString('main'), await project.renderScene('main')];
    await project.dispose();
    const { left, right, top, bottom } = contentBounds!;
    return { svg, middle: { x: Math.round((left + right) / 2), y: Math.round((top + bottom) / 2) } };
  }

  /** Has a project's diagram open with a point of it at the middle of a window of this size. */
  async lookAt(name: string, at: { x: number; y: number }, width: number, height: number): Promise<void> {
    const kept = this.projects.get(name)!;
    const project = await Project.openProtobuf(kept.data);
    const { models } = JSON.parse(await project.serializeJson()) as JsonProject;
    const view = {
      ...models[0].views![0],
      viewBox: { x: width / 2 - at.x, y: height / 2 - at.y, width, height },
      zoom: 1,
    };
    await project.applyPatch({
      models: [{ name: 'main', ops: [{ type: 'upsertView', payload: { index: 0, view } }] }],
    });
    kept.data = await project.serializeProtobuf();
    await project.dispose();
  }

  /** A project as it was last saved. */
  async saved(name: string): Promise<JsonModel> {
    const project = await Project.openProtobuf(this.projects.get(name)!.data);
    const json = JSON.parse(await project.serializeJson()) as JsonProject;
    await project.dispose();
    return json.models[0];
  }

  /** Opens a project in the app. Without runs, no results are drawn. */
  async open(page: Page, name: string, { runs = true } = {}): Promise<void> {
    await this.visit(page, `/me/${name}`, { runs });
    await expect(page.locator('.simlin-canvas canvas')).toBeVisible({ timeout: 60_000 });
  }

  /** Has the app show the page at a path, and lets nothing go out to anywhere else. */
  async visit(page: Page, path: string, { runs = true } = {}): Promise<void> {
    await page.route('**', (route) =>
      /^(data|blob):/.test(route.request().url()) || route.request().url().startsWith(this.url)
        ? route.continue()
        : route.abort(),
    );
    await page.addInitScript((runs) => {
      const hold = ((window as unknown as HeldWindow).heldWorker = { delay: 0, refuse: 0 });
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (
        this: Worker,
        message: { type: string; requestId: number },
        transfer?: Transferable[],
      ) {
        if (message.type === 'simNew' && !runs) {
          return;
        }
        if (message.type !== 'projectApplyPatch') {
          post.call(this, message, transfer ?? []);
        } else if (hold.refuse > 0) {
          hold.refuse--;
          const error = { name: 'Error', message: 'The engine would not have it' };
          const data = { type: 'error', requestId: message.requestId, error };
          setTimeout(() => this.dispatchEvent(new MessageEvent('message', { data })), hold.delay);
        } else {
          setTimeout(() => post.call(this, message, transfer ?? []), hold.delay);
        }
      } as typeof post;
    }, runs);
    await page.goto(`${this.url}${path}`);
  }
}

/** Has the engine's worker wait before each edit it takes, or refuse the next ones. */
export async function holdWorker(page: Page, hold: Partial<WorkerHold>): Promise<void> {
  await page.evaluate((next) => void Object.assign((window as unknown as HeldWindow).heldWorker, next), hold);
}
