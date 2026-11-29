// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! How a fresh layout is made.

/// How hard a layout is searched for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutSearch {
    /// A sound diagram, quickly: one start, searched once.
    Quick,
    /// The diagram made for someone to read.
    #[default]
    Thorough,
}

/// How a fresh layout is made. A layout is deterministic for a model and a
/// configuration.
#[derive(Clone, Debug)]
pub struct LayoutConfig {
    /// What the search's choices are drawn from.
    pub seed: u64,
    pub search: LayoutSearch,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        LayoutConfig {
            seed: 42,
            search: LayoutSearch::default(),
        }
    }
}
