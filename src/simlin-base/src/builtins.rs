// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A call as it is written ([`UntypedBuiltinFn`]), where in its text a thing is
//! ([`Loc`]), and the inputs of the functions that are models ([`stdlib_args`]).
//! The builtin functions are in [`crate::function`].

use std::fmt;

use crate::parse::Span;

/// Loc describes a location in an equation by the starting point and ending point.
/// Equations are strings typed by humans for a single variable -- u16 is long enough.
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default, Hash)]
pub struct Loc {
    pub start: u16,
    pub end: u16,
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.start, self.end)
    }
}

impl Loc {
    pub fn new(start: usize, end: usize) -> Self {
        Loc {
            start: start as u16,
            end: end as u16,
        }
    }
}

impl From<Span> for Loc {
    /// A position that is too far on is the furthest that there can be.
    fn from(span: Span) -> Self {
        let at = |offset: u32| u16::try_from(offset).unwrap_or(u16::MAX);
        Loc {
            start: at(span.start),
            end: at(span.end),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
/// An unresolved builtin call: the function's lowercased name and its
/// arguments. The arguments are a `Box<[Expr]>` rather than a `Vec` so a
/// node holds exactly the arguments it has: an argument list is fixed once
/// parsed, and a `Vec` grown by `push` keeps `Vec`'s minimum capacity of four
/// slots.
pub struct UntypedBuiltinFn<Expr>(pub String, pub Box<[Expr]>);

/// The inputs of a function that is a model of the standard library, in the order that
/// a call has its arguments in; None for any other name.
pub fn stdlib_args(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "smth1" | "smth3" | "delay1" | "delay3" | "trend" => {
            Some(&["input", "delay_time", "initial_value"])
        }
        "npv" => Some(&["stream", "discount_rate", "initial_value", "factor"]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_past_the_furthest_there_is_is_the_furthest() {
        let of = |start, end| Loc::from(Span { start, end });
        assert_eq!(of(3, 65_535), Loc::new(3, 65_535));
        assert_eq!(of(65_534, 65_536), Loc::new(65_534, 65_535));
        assert_eq!(of(70_000, u32::MAX), Loc::new(65_535, 65_535));
    }

    /// The inputs that a call is said to have are the ones that the library's model has.
    #[test]
    fn a_library_function_has_the_inputs_of_its_model() {
        for name in crate::stdlib::MODEL_NAMES {
            let Some(inputs) = stdlib_args(name) else {
                assert!(name.starts_with("systems_"), "{name}");
                continue;
            };
            let model = crate::stdlib::get(name).unwrap();
            for input in inputs {
                assert!(model.get_variable(input).is_some(), "{name}.{input}");
            }
        }
    }
}
