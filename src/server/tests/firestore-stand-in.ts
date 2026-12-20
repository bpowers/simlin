// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// A Firestore client over a Map, for what FirestoreTable calls on one row at a
// time and FirestoreDatabase on the rows of a project. It keeps the one rule of the real service that decides which projects
// can be stored: a document over 1 MiB is refused, by the sizes documented at
// firebase.google.com/docs/firestore/quotas and .../storage-size. The shape of
// that refusal is a guess: it was not seen from the real service.

import type { Firestore } from 'firebase-admin/firestore';

export type Row = Record<string, unknown>;

const MaxDocumentBytes = 1024 * 1024;

const stringSize = (s: string): number => Buffer.byteLength(s, 'utf8') + 1;

function valueSize(value: unknown): number {
  if (value === null || typeof value === 'boolean') {
    return 1;
  }
  if (typeof value === 'number') {
    return 8;
  }
  if (typeof value === 'string') {
    return stringSize(value);
  }
  if (Buffer.isBuffer(value)) {
    return value.length;
  }
  if (Array.isArray(value)) {
    return value.reduce<number>((sum, item) => sum + valueSize(item), 0);
  }
  if (typeof value === 'object') {
    return 32 + fieldsSize(value as Row);
  }
  throw new Error(`Firestore takes no ${typeof value}`);
}

function fieldsSize(row: Row): number {
  return Object.entries(row).reduce((sum, [name, value]) => sum + stringSize(name) + valueSize(value), 0);
}

export function documentSize(collection: string, id: string, row: Row): number {
  return 16 + stringSize(collection) + stringSize(id) + fieldsSize(row) + 32;
}

export function firestoreStandIn(): { client: Firestore; rows: (collection: string) => Map<string, Row> } {
  const collections = new Map<string, Map<string, Row>>();
  const rows = (name: string): Map<string, Row> => {
    let existing = collections.get(name);
    if (existing === undefined) {
      existing = new Map();
      collections.set(name, existing);
    }
    return existing;
  };
  const put = async (name: string, id: string, row: Row): Promise<void> => {
    const size = documentSize(name, id, row);
    if (size > MaxDocumentBytes) {
      throw Object.assign(new Error(`3 INVALID_ARGUMENT: ${size} bytes`), { code: 3 });
    }
    rows(name).set(id, row);
  };
  const doc = (name: string, id: string) => ({
    get: async () => {
      const row = rows(name).get(id);
      return { exists: row !== undefined, get: (field: string) => row?.[field] };
    },
    create: async (row: Row) => {
      if (rows(name).has(id)) {
        throw Object.assign(new Error('6 ALREADY_EXISTS'), { code: 6 });
      }
      await put(name, id, row);
    },
    update: (row: Row) => put(name, id, { ...rows(name).get(id), ...row }),
    delete: async () => {
      rows(name).delete(id);
    },
  });
  type Doc = ReturnType<typeof doc>;
  const client = {
    collection: (name: string) => ({
      doc: (id: string) => doc(name, id),
      where: (field: string, _is: '==', value: unknown) => ({
        get: async () => ({
          docs: [...rows(name)].filter(([, row]) => row[field] === value).map(([id]) => ({ id, ref: doc(name, id) })),
        }),
      }),
    }),
    batch: () => {
      const deleted: Doc[] = [];
      return {
        delete: (ref: Doc) => deleted.push(ref),
        commit: () => Promise.all(deleted.map((ref) => ref.delete())),
      };
    },
    runTransaction: (run: (tx: unknown) => Promise<void>) =>
      run({ get: (ref: Doc) => ref.get(), update: (ref: Doc, row: Row) => ref.update(row) }),
  };
  return { client: client as unknown as Firestore, rows };
}
