// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The MCP server of Simlin's agent tools, over models in files. `main.rs` runs it
//! on stdin and stdout.

#![deny(unsafe_code)]

mod create_model;
pub mod files;
pub mod models;
mod relationships;
pub mod server;
pub mod tools;
