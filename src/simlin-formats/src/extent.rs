// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! How deep a formula of a format with a grammar of its own may be, Vensim's and
//! the systems format's, for a parser that goes down into what it reads on the
//! stack. The limits are those of an equation, which each formula becomes.

use simlin_base::ast::TALLEST;
use simlin_base::parse::DEEPEST;

/// How deep a parser is, and how tall the tree is that it read last.
#[derive(Default)]
pub(crate) struct Extent {
    inside: u32,
    height: u32,
}

impl Extent {
    /// Goes into something, or says that it is too deep.
    pub(crate) fn enter(&mut self) -> Result<(), &'static str> {
        self.inside += 1;
        if self.inside > DEEPEST {
            return Err("this is nested too deeply");
        }
        Ok(())
    }

    pub(crate) fn leave(&mut self) {
        self.inside -= 1;
    }

    /// How tall the last one was.
    pub(crate) fn height(&self) -> u32 {
        self.height
    }

    /// That the last one is a name or a number, or has nothing in it.
    pub(crate) fn leaf(&mut self) {
        self.height = 0;
    }

    /// That the last one is over the one before it and another that is `other`
    /// tall, or says that it is too tall.
    pub(crate) fn over(&mut self, other: u32) -> Result<(), &'static str> {
        self.height = self.height.max(other) + 1;
        if self.height > TALLEST {
            return Err("this is too long for one expression");
        }
        Ok(())
    }
}
