// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The allocator of the wasm module: wasmalloc, but for how a large buffer grows.
//!
//! wasmalloc 0.1.1 puts a buffer that grows past 40 KiB at the start of the free
//! room at the end of memory, where it can go on growing in place, and never in a
//! hole further down. While one such buffer is alive the next goes above it, and
//! the room below is not used for one again. A project that is open keeps some
//! from each edit to the next, so memory grew with every edit and, being wasm
//! memory, never shrank: C-LEARN took 564 MB after 300 edits, and stays at 58
//! with this.
//!
//! So a buffer that grows past that size is given a new block, as a buffer of
//! that size is, which goes in the lowest hole that it fits. It is copied each
//! time, which for one that doubles is twice its bytes in all.

use std::alloc::{GlobalAlloc, Layout};

use wasmalloc::bins::MEDIUM_MAX_OBJ_SIZE;

pub struct Allocator(wasmalloc::WasmAlloc);

impl Allocator {
    pub const fn new() -> Allocator {
        Allocator(wasmalloc::WasmAlloc::new())
    }
}

// SAFETY: every call is wasmalloc's, with the arguments that were given, but for
// `realloc`, which where it does not call wasmalloc's does what that is defined
// to do by its other calls.
unsafe impl GlobalAlloc for Allocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.0.alloc(layout)
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.0.alloc_zeroed(layout)
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.0.dealloc(ptr, layout)
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size <= MEDIUM_MAX_OBJ_SIZE || new_size <= layout.size() {
            return self.0.realloc(ptr, layout, new_size);
        }
        // The caller sees to it that the new size is one a layout can have.
        let new = self
            .0
            .alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
        if !new.is_null() {
            std::ptr::copy_nonoverlapping(ptr, new, layout.size());
            self.0.dealloc(ptr, layout);
        }
        new
    }
}
