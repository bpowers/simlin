// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Lets go of what a collected object held outside the heap that is collected. A
// record must not reach its owner, which would then never be collected.
type FinalizerRecord = { release: () => void };

interface FinalizationRegistryLike<T> {
  register(target: object, heldValue: T, unregisterToken?: object): void;
  unregister(unregisterToken: object): boolean;
}

interface FinalizationRegistryConstructorLike {
  new <T>(cleanup: (heldValue: T) => void): FinalizationRegistryLike<T>;
}

const FinalizationRegistryImpl = (globalThis as { FinalizationRegistry?: FinalizationRegistryConstructorLike })
  .FinalizationRegistry;

const registry: FinalizationRegistryLike<FinalizerRecord> | null = FinalizationRegistryImpl
  ? new FinalizationRegistryImpl<FinalizerRecord>((held) => {
      try {
        held.release();
      } catch {
        // Best-effort cleanup only.
      }
    })
  : null;

export function registerFinalizer<T>(owner: object, held: T, dispose: (held: T) => void): void {
  registry?.register(owner, { release: () => dispose(held) }, owner);
}

export function unregisterFinalizer(owner: object): void {
  registry?.unregister(owner);
}
