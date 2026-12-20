// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is known of a builtin function by its name, for what reads and writes
//! equations as text: the names that one goes by, and how it takes each of its
//! arguments ([`BuiltinSig`]).
//!
//! What a call comes to, and how many arguments it may have, is simlin-compiler's
//! (`function.rs` there).

use std::fmt;
use std::sync::LazyLock;

use crate::common::IdentMap;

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

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
/// An unresolved builtin call: the function's lowercased name and its
/// arguments. The arguments are a `Box<[Expr]>` rather than a `Vec` so a
/// node holds exactly the arguments it has: an argument list is fixed once
/// parsed, and a `Vec` grown by `push` keeps `Vec`'s minimum capacity of four
/// slots.
pub struct UntypedBuiltinFn<Expr>(pub String, pub Box<[Expr]>);

/// How a builtin takes one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// A value, for each element of the equation it is in.
    Scalar,
    /// An array. `whole` says what a name of the equation's own dimension means in it:
    /// that whole dimension (`VECTOR SORT ORDER(x[D], 1)` over `D` sorts all of `x`),
    /// or the element that is being worked out (`SUM(m[D, *])` is the sum of a row).
    Array { whole: bool },
    /// A table to look something up in, by its variable's name.
    Table,
    /// The name of a variable, which is not read (`ISMODULEINPUT`).
    Ident,
}

/// A builtin function, by its names and how it takes its arguments.
#[derive(Debug)]
pub struct BuiltinSig {
    /// The canonical lowercase name.
    pub name: &'static str,
    /// Its other names.
    pub aliases: &'static [&'static str],
    /// One for each argument that a call may have. A builtin that takes any number of
    /// them lists one, which every argument is.
    pub arg_kinds: &'static [ArgKind],
    /// With one argument it makes one value of all in an array, whatever `arg_kinds`
    /// says of more: XMILE 1.0 section 3.7.1.3 has `MAX(A)`, `MIN(A)` and `MEAN(A)`
    /// beside the `MAX(x, y)` and `MIN(x, y)` of section 3.5.
    pub unary_reduces: bool,
}

const VALUE: ArgKind = ArgKind::Scalar;
const REDUCED: ArgKind = ArgKind::Array { whole: false };
const WHOLE: ArgKind = ArgKind::Array { whole: true };
const TABLE: ArgKind = ArgKind::Table;

const fn sig(name: &'static str, arg_kinds: &'static [ArgKind]) -> BuiltinSig {
    BuiltinSig {
        name,
        aliases: &[],
        arg_kinds,
        unary_reduces: false,
    }
}

/// One that has another name.
const fn also(name: &'static str, alias: &'static [&'static str]) -> BuiltinSig {
    BuiltinSig {
        aliases: alias,
        ..sig(name, &[])
    }
}

const fn or_reduces(name: &'static str, arg_kinds: &'static [ArgKind]) -> BuiltinSig {
    BuiltinSig {
        unary_reduces: true,
        ..sig(name, arg_kinds)
    }
}

impl BuiltinSig {
    /// Every one.
    pub const ALL: &'static [BuiltinSig] = &[
        sig("lookup", &[TABLE, VALUE]),
        sig("lookup_forward", &[TABLE, VALUE]),
        sig("lookup_backward", &[TABLE, VALUE]),
        sig("lookup_extrapolate", &[TABLE, VALUE]),
        sig("abs", &[VALUE]),
        sig("arccos", &[VALUE]),
        sig("arcsin", &[VALUE]),
        sig("arctan", &[VALUE]),
        sig("cos", &[VALUE]),
        sig("exp", &[VALUE]),
        sig("int", &[VALUE]),
        sig("ln", &[VALUE]),
        sig("log10", &[VALUE]),
        sig("round", &[VALUE]),
        sig("sign", &[VALUE]),
        sig("sin", &[VALUE]),
        sig("sqrt", &[VALUE]),
        sig("tan", &[VALUE]),
        sig("trunc", &[VALUE]),
        sig("init", &[VALUE]),
        sig("inf", &[]),
        sig("pi", &[]),
        sig("time", &[]),
        sig("ismoduleinput", &[ArgKind::Ident]),
        sig("quantum", &[VALUE, VALUE]),
        sig("rem", &[VALUE, VALUE]),
        sig("step", &[VALUE, VALUE]),
        sig("previous", &[VALUE, VALUE]),
        sig("pulse", &[VALUE, VALUE, VALUE]),
        sig("ramp", &[VALUE, VALUE, VALUE]),
        sig("safediv", &[VALUE, VALUE, VALUE]),
        sig("sshape", &[VALUE, VALUE, VALUE]),
        sig("size", &[REDUCED]),
        sig("stddev", &[REDUCED]),
        sig("sum", &[REDUCED]),
        also("time_step", &["dt"]),
        also("initial_time", &["starttime"]),
        also("final_time", &["stoptime"]),
        or_reduces("max", &[VALUE, VALUE]),
        or_reduces("min", &[VALUE, VALUE]),
        // Of several it is the mean of the values, whatever is around it: Stella's
        // output for `MEAN(1, 2, ..., 9, TIME)` in
        // test/test-models/tests/builtin_mean, and XMILE has only the mean of an array.
        or_reduces("mean", &[VALUE]),
        // It takes the elements that its arguments mark, and a name of the equation's
        // dimension is an element: Vensim's `!` marks what is gone through, and
        // `q[DimB] = VECTOR SELECT(e[DimA!,DimB], c[DimA!], ...)` in
        // test/sdeverywhere/models/vector has a sum for each of `DimB`.
        sig("vector_select", &[REDUCED, REDUCED, VALUE, VALUE, VALUE]),
        sig("vector_elm_map", &[WHOLE, WHOLE]),
        sig("vector_sort_order", &[WHOLE, VALUE]),
        sig("rank", &[WHOLE, VALUE]),
        sig("allocate_available", &[WHOLE, WHOLE, VALUE]),
        sig("allocate_by_priority", &[WHOLE, WHOLE, VALUE, VALUE, VALUE]),
    ];

    /// The one that a (lowercased) name or another of its names is of.
    pub fn by_name(name: &str) -> Option<&'static BuiltinSig> {
        static BY_NAME: LazyLock<IdentMap<&'static str, &'static BuiltinSig>> =
            LazyLock::new(|| {
                let names = |sig: &'static BuiltinSig| sig.names().map(move |name| (name, sig));
                BuiltinSig::ALL.iter().flat_map(names).collect()
            });
        BY_NAME.get(name).copied()
    }

    /// All of its names, its own first.
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.name).chain(self.aliases.iter().copied())
    }

    /// Whether it takes nothing, and so is written without parentheses.
    pub fn is_bare(&self) -> bool {
        self.arg_kinds.is_empty()
    }
}

/// Whether a name, in letters of either case, is of a builtin that takes no arguments.
///
/// The parser asks it of every name that is read, so it goes through a short list and
/// makes nothing.
pub fn is_0_arity_builtin_fn_ci(name: &str) -> bool {
    const NAMES: [&str; 9] = [
        "inf",
        "pi",
        "time",
        "time_step",
        "dt",
        "initial_time",
        "starttime",
        "final_time",
        "stoptime",
    ];
    NAMES
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
}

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

/// Whether a (lowercased) name is of a function that is a model of the standard
/// library: one with [`stdlib_args`], or `delay`, `delayn` or `smthn`, which is one of
/// those by its number of arguments or its order.
pub fn is_stdlib_module_function(func_name: &str) -> bool {
    matches!(func_name, "delay" | "delayn" | "smthn") || stdlib_args(func_name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_of_one_builtin() {
        let mut seen = std::collections::BTreeSet::new();
        for sig in BuiltinSig::ALL {
            for name in sig.names() {
                assert!(seen.insert(name), "{name} is of two");
                assert_eq!(name, name.to_lowercase());
                assert_eq!(BuiltinSig::by_name(name).unwrap().name, sig.name);
            }
        }
        assert!(BuiltinSig::by_name("lookupz").is_none());
    }

    /// The list that the parser goes by has what the table says takes nothing.
    #[test]
    fn a_builtin_is_bare_by_the_list_if_the_table_says_so() {
        for sig in BuiltinSig::ALL {
            for name in sig.names() {
                assert_eq!(is_0_arity_builtin_fn_ci(name), sig.is_bare(), "{name}");
                assert_eq!(
                    is_0_arity_builtin_fn_ci(&name.to_uppercase()),
                    sig.is_bare()
                );
            }
        }
        // `\u{212a}`, the sign of the kelvin, is `k` in lower case.
        for name in ["", "pip", "tim\u{e9}", "\u{212a}"] {
            assert!(!is_0_arity_builtin_fn_ci(name), "{name}");
        }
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
