// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The names of the variables that nobody wrote, which are made on the way to
//! those that somebody did.

use std::fmt::Write;

use simlin_base::names::PATH;

/// What the name of every variable that nobody wrote starts with. No name a
/// person can write does.
pub const HIDDEN: char = '$';

/// A name for the `n`th variable that is made on the way to `parent`'s value,
/// `what` being what it is for.
pub fn hidden(parent: &str, what: &str, n: usize) -> String {
    let mut s = String::with_capacity(parent.len() + what.len() + 8);
    write!(s, "{HIDDEN}{parent}{PATH}{n}{PATH}{what}").expect("writing to a string does not fail");
    s
}
