// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a save into a file does whatever its format is: puts its edits in the
//! text, and tells which part of the file is which of the edited model.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;

/// A place in a text and what stands there instead.
pub(crate) type Edit = (Range<usize>, String);

/// `text` with its edits made. One inside a place that another takes away goes
/// with it.
pub(crate) fn with_edits(text: &str, mut edits: Vec<Edit>) -> String {
    // What is put before a place comes before what the place itself becomes,
    // and what is put in one place stays in the order it was put there.
    edits.sort_by_key(|(at, _)| (at.start, at.end));
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, new) in edits {
        if at.start < done {
            continue;
        }
        out.push_str(&text[done..at.start]);
        out.push_str(&new);
        done = at.end;
    }
    out.push_str(&text[done..]);
    out
}

/// For each of `is` the place in `was` of the one with its key, and for each of
/// `was` whether it is one's: by the first keys, then those left by the next. Of
/// several with one key the first is the first's.
pub(crate) fn paired<K: Hash + Eq, const N: usize>(
    was: [Vec<K>; N],
    is: [Vec<K>; N],
) -> (Vec<Option<usize>>, Vec<bool>) {
    let mut fellows = vec![None; is[0].len()];
    let mut taken = vec![false; was[0].len()];
    for (was, is) in was.into_iter().zip(is) {
        let mut free: HashMap<K, VecDeque<usize>> = HashMap::new();
        for (at, key) in was.into_iter().enumerate().filter(|(at, _)| !taken[*at]) {
            free.entry(key).or_default().push_back(at);
        }
        for (fellow, key) in fellows.iter_mut().zip(is).filter(|(f, _)| f.is_none()) {
            *fellow = free.get_mut(&key).and_then(VecDeque::pop_front);
            if let Some(at) = fellow {
                taken[*at] = true;
            }
        }
    }
    (fellows, taken)
}
