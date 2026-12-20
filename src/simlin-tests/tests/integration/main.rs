// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The engine crates' single integration-test harness.
//!
//! All integration tests are modules of this one binary rather than separate
//! `tests/*.rs` files. Each top-level test file becomes its own ~100MB binary
//! that statically links the full dependency graph, and on macOS every fresh
//! binary pays a serialized first-exec security scan (~1-3s each), which blew
//! the pre-commit `cargo test` wall-clock budget. One harness per crate keeps
//! link time, disk, and scan cost constant as tests grow. See GH issue #706.
//!
//! Add new integration tests as a `mod` here, not as a new file directly
//! under `tests/`. The one exception is `tests/vm_alloc.rs`, which installs a
//! counting `#[global_allocator]` and therefore must remain its own process.
//!
//! Feature gating: `file_io` is always on for this harness -- the package's
//! edge onto the engine asks for it (see Cargo.toml), because `file_io` gates a
//! production dependency, not test coverage (GH #925). No module here needs
//! another feature. One that comes to need one gates itself with
//! `#[cfg(feature = ...)]` on its `mod` line rather than taking a
//! `required-features` entry, which would skip the whole harness when the
//! feature is off.

mod test_helpers;

mod array_values;
mod broken_equations;
mod build_determinism;
mod compiler_vector;
mod conveyors;
mod corpus;
mod diagram;
mod element_subscripts;
mod field_edits;
mod import_losses;
mod json_patch;
mod json_roundtrip;
mod layout;
mod loops;
mod ltm_array_agg;
mod ltm_discovery_large_models;
mod ltm_dt_invariance;
mod ltm_flow_to_stock;
mod ltm_frozen_clock;
mod ltm_integration_method;
mod ltm_loop_nodes;
mod ltm_relative_scores;
mod ltm_replay;
mod ltm_snapshot_inputs;
mod mdl_roundtrip;
mod mdl_saves_of_arrays;
mod mdl_saves_of_edits;
mod mdl_saves_of_names;
mod mdl_saves_of_xmile;
mod mdl_saves_with_a_view;
mod mdl_vensim_truth;
mod metasd_macros;
mod recorded;
mod roundtrip;
mod save_meaning;
mod simulate;
mod simulate_ltm;
mod simulate_ltm_pinned;
mod simulate_systems;
mod stored_projects;
mod systems_roundtrip;
mod two_engines;
mod two_engines_loops;
mod units_of_large_models;
mod units_side_by_side;
mod vdf_alias_decoder;
mod vdf_data_grid;
mod vdf_multidim;
// Differential parity harness: pins the Rust reader against the Python
// tools/vdf_xray.py inspector by shelling out to python3 (no cargo feature
// needed; python3 is already a repo prerequisite via the pysimlin pre-commit
// step).
mod vdf_parity;
mod vdf_sensitivity;
mod vdf_structural_invariants;
mod ways_to_break;
mod what_is_said;
mod wrld3_ltm_panic;
