// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Pins the Table.create rejection contract: FirestoreTable maps the SDK's
// duplicate-document rejection (gRPC ALREADY_EXISTS, numeric code 6 -- see
// the comment in models/table-firestore.ts for the source citations) onto
// AlreadyExistsError so handlers can branch on "already exists" without
// duck-typing gRPC error shapes. Anything else must pass through untouched.
//
// Also pins what a stored row holds and how large a project fits in one.

import { createCipheriv } from 'crypto';

import { describe, it, expect } from '@rstest/core';
import type { Firestore } from 'firebase-admin/firestore';

import { FirestoreDatabase } from '../models/db-firestore';
import { AlreadyExistsError, type Table, TooLargeError } from '../models/table';
import { FirestoreTable } from '../models/table-firestore';
import { createFile } from '../project-creation';
import { File } from '../schemas/file_pb';
import { firestoreStandIn, type Row } from './firestore-stand-in';

interface FakeTx {
  get: (ref: unknown) => Promise<{ get: (key: string) => unknown }>;
  update: (ref: unknown, doc: unknown) => void;
}

function tableWithCreate(create: () => Promise<unknown>): FirestoreTable<File> {
  const fake = {
    collection: () => ({
      doc: () => ({ create }),
    }),
  } as unknown as Firestore;
  return new FirestoreTable(File, { db: fake, name: 'files' });
}

function grpcAlreadyExists(): Error {
  // The shape @google-cloud/firestore rejects with when the doc exists.
  return Object.assign(new Error('6 ALREADY_EXISTS: Document already exists: projects/p/databases/(default)'), {
    code: 6,
  });
}

describe('FirestoreTable.create duplicate mapping', () => {
  it('maps the gRPC numeric ALREADY_EXISTS code onto AlreadyExistsError', async () => {
    const table = tableWithCreate(() => Promise.reject(grpcAlreadyExists()));
    await expect(table.create('file-1', new File())).rejects.toBeInstanceOf(AlreadyExistsError);
  });

  it('maps a string already-exists code (firebase-admin style) the same way', async () => {
    const err = Object.assign(new Error('already exists'), { code: 'already-exists' });
    const table = tableWithCreate(() => Promise.reject(err));
    await expect(table.create('file-1', new File())).rejects.toBeInstanceOf(AlreadyExistsError);
  });

  it('passes through unrelated rejections unchanged', async () => {
    const err = Object.assign(new Error('14 UNAVAILABLE: connection dropped'), { code: 14 });
    const table = tableWithCreate(() => Promise.reject(err));
    await expect(table.create('file-1', new File())).rejects.toBe(err);
  });

  it('resolves normally when the backend accepts the write', async () => {
    const table = tableWithCreate(() => Promise.resolve({}));
    await expect(table.create('file-1', new File())).resolves.toBeUndefined();
  });
});

// update's contract: `null` means exactly "a precondition did not hold" --
// the optimistic-concurrency signal the save handler turns into a 409 and
// the client turns into destructive conflict recovery. A transport failure
// disguised as null would drive users into that flow during an outage.
describe('FirestoreTable.update failure semantics', () => {
  function tableWithStoredDoc(stored: Record<string, unknown>): { table: FirestoreTable<File>; updates: unknown[] } {
    const updates: unknown[] = [];
    const fake = {
      collection: () => ({ doc: () => ({}) }),
      runTransaction: (fn: (tx: FakeTx) => Promise<void>) =>
        fn({
          get: () => Promise.resolve({ get: (key: string) => stored[key] }),
          update: (_ref: unknown, doc: unknown): void => {
            updates.push(doc);
          },
        }),
    } as unknown as Firestore;
    return { table: new FirestoreTable(File, { db: fake, name: 'files' }), updates };
  }

  it('returns null when a precondition does not hold, without writing', async () => {
    const { table, updates } = tableWithStoredDoc({ version: 2 });
    await expect(table.update('file-1', { version: 1 }, new File())).resolves.toBeNull();
    expect(updates).toHaveLength(0);
  });

  it('applies the write and returns the pb when preconditions hold', async () => {
    const { table, updates } = tableWithStoredDoc({ version: 1 });
    const pb = new File();
    await expect(table.update('file-1', { version: 1 }, pb)).resolves.toBe(pb);
    expect(updates).toHaveLength(1);
  });

  it('propagates transport failures instead of disguising them as precondition misses', async () => {
    const err = Object.assign(new Error('14 UNAVAILABLE: connection dropped'), { code: 14 });
    const fake = {
      collection: () => ({ doc: () => ({}) }),
      runTransaction: () => Promise.reject(err),
    } as unknown as Firestore;
    const table = new FirestoreTable(File, { db: fake, name: 'files' });
    await expect(table.update('file-1', { version: 1 }, new File())).rejects.toBe(err);
  });
});

// How large a project can be. A row holds the message once, as bytes, beside the
// plain fields a query can name, and compressed only when the bytes do not fit.
describe('FirestoreTable rows of large projects', () => {
  // The most the deploy before compression could store: it kept the contents a
  // second time, as base64, in the same row.
  const LargestBefore = 449_000;

  // Bytes gzip cannot shrink, and bytes it can.
  const noise = (n: number): Buffer =>
    createCipheriv('aes-128-ctr', Buffer.alloc(16), Buffer.alloc(16)).update(Buffer.alloc(n));
  const text = (n: number): Buffer =>
    Buffer.from('population = births - deaths\n'.repeat(Math.ceil(n / 29))).subarray(0, n);

  function fileWith(contents: Uint8Array): File {
    return createFile('alice/large', 'alice', undefined, contents);
  }

  // The production wiring of the table, over a client that refuses what
  // Firestore documents that it refuses.
  function files(): { table: Table<File>; rows: Map<string, Row> } {
    const { client, rows } = firestoreStandIn();
    return { table: new FirestoreDatabase(client).file, rows: rows('files') };
  }

  const stored: ReadonlyArray<{ what: string; contents: Buffer; compressed: boolean }> = [
    { what: 'a small project', contents: text(1000), compressed: false },
    { what: 'a project with nothing in it', contents: Buffer.alloc(0), compressed: false },
    { what: 'the largest project the deploy before stored', contents: noise(LargestBefore), compressed: false },
    { what: 'the largest that fits as it is', contents: noise(999_000), compressed: false },
    { what: 'one that fits only when compressed', contents: text(1_100_000), compressed: true },
    { what: 'one of the most the server accepts in a request', contents: text(7_500_000), compressed: true },
  ];
  for (const { what, contents, compressed } of stored) {
    it(`stores ${what} and reads it back`, async () => {
      const { table, rows } = files();
      const file = fileWith(contents);
      await table.create(file.getId(), file);
      const read = await table.findOne(file.getId());
      expect(Buffer.compare(read!.serializeBinary(), file.serializeBinary())).toBe(0);

      const row = rows.get(file.getId())!;
      // A query still finds the file by its project; the contents are not repeated.
      expect(row.projectId).toBe('alice/large');
      expect(Object.keys(row)).not.toContain('projectContents');
      // What is not compressed is what every deploy has read: the message itself.
      expect(Buffer.compare(row.value as Buffer, file.serializeBinary()) === 0).toBe(!compressed);
    });
  }

  it('refuses a project too large even when compressed, and writes nothing', async () => {
    const { table, rows } = files();
    const file = fileWith(noise(1_100_000));
    await expect(table.create(file.getId(), file)).rejects.toBeInstanceOf(TooLargeError);
    expect(rows.size).toBe(0);
  });

  it('reads the rows of the deploys before it: the contents as bytes and again as base64', async () => {
    const { table, rows } = files();
    const file = fileWith(noise(1000));
    rows.set(file.getId(), { ...file.toObject(), value: Buffer.from(file.serializeBinary()) });
    const read = await table.findOne(file.getId());
    expect(Buffer.compare(read!.serializeBinary(), file.serializeBinary())).toBe(0);
  });

  it('a compressed row is an error to a deploy that cannot read it, never an empty project', async () => {
    const { table, rows } = files();
    const file = fileWith(text(1_100_000));
    await table.create(file.getId(), file);
    const value = rows.get(file.getId())!.value as Buffer;
    expect(() => File.deserializeBinary(value)).toThrow();
  });
});
