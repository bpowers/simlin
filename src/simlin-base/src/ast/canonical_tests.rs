// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::HashSet;

use proptest::prelude::*;

use super::*;
use crate::ast::expr0_strategy::expr_strategy;
use crate::ast::print_eqn;

fn parse(text: &str) -> Expr0 {
    Expr0::new(text)
        .unwrap_or_else(|e| panic!("`{text}` does not parse: {e:?}"))
        .unwrap_or_else(|| panic!("`{text}` is empty"))
}

fn no_macro(_: &str) -> bool {
    false
}

fn canonical(text: &str) -> CanonicalEqn {
    parse(text).canonical(&no_macro)
}

/// Which spellings a reader of the text would call one equation
/// ([`Expr0::eq_ignoring_loc`]), and which have one canonical form.
#[test]
fn spellings_of_one_equation_share_a_canonical_form() {
    // (a, b, the same to a reader, the same in canonical form)
    let rows = [
        ("600000", "6e+05", true, true),
        (".12", "0.12", true, true),
        ("0.0001", "1e-04", true, true),
        ("\"Heat Loss\" + 1", "heat_loss + 1", true, true),
        ("Heat_Loss + 1", "heat_loss + 1", true, true),
        ("x[A1] * 2", "x[a1] * 2", true, true),
        ("x[*:Dim]", "x[*:dim]", true, true),
        ("MAX(a, b)", "max(a,b)", true, true),
        ("VECTOR ELM MAP(a, b)", "vector_elm_map(a, b)", true, true),
        ("a // b", "safediv(a, b)", true, true),
        ("IF a THEN b ELSE 1", "if (a) then (b) else (1)", true, true),
        ("a   +   b", "a + b", true, true),
        // Several names of one thing.
        ("MODULO(a, 3)", "a mod 3", false, true),
        ("PI()", "3.141592653589793", false, true),
        ("SIN(PI())", "sin(3.141592653589793)", false, true),
        ("INF()", "1e400", false, true),
        ("inf", "1e400", false, true),
        ("STARTTIME", "INITIAL_TIME", false, true),
        ("DT * 2", "time_step * 2", false, true),
        // Never the same: these are computed differently, or read a different
        // thing.
        ("a + b", "b + a", false, false),
        ("1 * INT(a / 1)", "QUANTUM(a, 1)", false, false),
        ("0.1 + 0.2", "0.30000000000000004", false, false),
        ("1e400", "\"inf\"", false, false),
        ("PI()", "\"pi\"", false, false),
        ("NaN", "\"nan\"", false, false),
        ("a.b", "\"a.b\"", false, false),
        ("-a", "0 - a", false, false),
        ("a - (b - 1)", "a - b - 1", false, false),
    ];
    for (a, b, to_a_reader, in_form) in rows {
        assert_eq!(parse(a).eq_ignoring_loc(&parse(b)), to_a_reader, "{a}, {b}");
        assert_eq!(canonical(a) == canonical(b), in_form, "{a}, {b}");
    }
}

/// A call the project defines a macro for is the macro's, which the engine
/// expands instead of rewriting: it is left as written.
#[test]
fn a_call_a_macro_takes_is_left_as_written() {
    let is_macro = |name: &str| matches!(name, "modulo" | "inf" | "pi" | "starttime");
    let with_macros = |text: &str| parse(text).canonical(&is_macro);
    for (a, b) in [
        ("MODULO(a, 3)", "a mod 3"),
        ("INF()", "1e400"),
        ("PI()", "3.141592653589793"),
        ("STARTTIME()", "INITIAL_TIME()"),
    ] {
        assert!(canonical(a) == canonical(b), "{a} and {b} with no macro");
        assert!(
            with_macros(a) != with_macros(b),
            "{a} and {b} beside a macro of the name"
        );
    }
    // A macro named for the builtin an alias stands for takes the builtin's
    // own name and leaves the alias the builtin: `DT` is the time step and
    // `TIME_STEP` the macro's value, so neither is respelled as the other.
    for sig in BuiltinSig::ALL {
        let target_is_macro = |name: &str| name == sig.name;
        let args = vec!["a"; sig.arg_kinds.len()].join(", ");
        for alias in sig.aliases {
            let (as_alias, as_name) = (format!("{alias}({args})"), format!("{}({args})", sig.name));
            let beside_macro = |text: &str| parse(text).canonical(&target_is_macro);
            assert!(
                beside_macro(&as_alias) != beside_macro(&as_name),
                "{alias} and {} beside a macro named {}",
                sig.name,
                sig.name
            );
        }
    }
}

/// Inside a subscript the engine reads an index literal otherwise than a
/// call, so no call is folded to a constant or an operator there; a number is
/// still its value and a builtin's alias still the builtin.
#[test]
fn no_call_is_folded_inside_a_subscript() {
    assert!(canonical("x[1e400]") != canonical("x[INF()]"));
    assert!(canonical("x[3.141592653589793]") != canonical("x[PI()]"));
    assert!(canonical("x[MODULO(i, 3)]") != canonical("x[i mod 3]"));
    assert!(canonical("x[MAX(1, INF())]") != canonical("x[MAX(1, 1e400)]"));
    assert!(canonical("x[6e+05]") == canonical("x[600000]"));
    assert!(canonical("x[STARTTIME]") == canonical("x[INITIAL_TIME]"));
}

/// Every other name in the builtin table is its builtin's.
#[test]
fn every_builtin_alias_is_its_builtin() {
    let mut aliases = 0;
    for sig in BuiltinSig::ALL {
        for alias in sig.aliases {
            aliases += 1;
            let args = vec!["a"; sig.arg_kinds.len()].join(", ");
            let (as_alias, as_name) = (format!("{alias}({args})"), format!("{}({args})", sig.name));
            assert!(
                canonical(&as_alias) == canonical(&as_name),
                "{alias} and {}",
                sig.name
            );
        }
    }
    assert!(aliases > 0, "the builtin table declares aliases");
}

/// A canonical form prints through the equation printer, a number as the one
/// spelling of its value.
#[test]
fn a_canonical_form_prints_as_an_equation() {
    for (text, printed) in [
        ("\"Heat Loss\"  *  6e+05", "heat_loss * 600000"),
        ("MAX( A , 1e-7 )", "max(a, 1e-7)"),
        ("PI() + INF()", "3.141592653589793 + Inf"),
        ("NAN", "NaN"),
        ("MODULO(a, 3)", "a mod 3"),
        ("x[\"A 1\", *:Dim, 2.0]", "x[a_1, *:dim, 2]"),
        ("1e16 + 0.00001 + 1e-6", "1e16 + 0.00001 + 1e-6"),
    ] {
        assert_eq!(canonical(text).to_string(), printed, "{text}");
    }
    assert!(CanonicalEqn::parse("a +", &no_macro).is_err());
    assert!(matches!(CanonicalEqn::parse("  ", &no_macro), Ok(None)));
}

/// Equal canonical forms hash alike, so a set of them holds one of each
/// equation.
#[test]
fn equal_canonical_forms_hash_alike() {
    let forms: HashSet<CanonicalEqn> = ["a + 6e+05", "A + 600000", "\"a\"+600000.0", "a + 1"]
        .into_iter()
        .map(canonical)
        .collect();
    assert_eq!(forms.len(), 2);
}

proptest! {
    /// An equation is the same as what it is printed as, and two that are the same to a
    /// reader have one canonical form, which is its own.
    #[test]
    fn what_is_the_same_to_a_reader_has_one_form(a in expr_strategy(), b in expr_strategy()) {
        let respelled = parse(&print_eqn(&a));
        prop_assert!(a.eq_ignoring_loc(&respelled), "{}", print_eqn(&a));
        let form = a.canonical(&no_macro);
        prop_assert!(form == respelled.canonical(&no_macro));
        prop_assert!(form.expr().canonical(&no_macro) == form, "{}", form);
        if a.eq_ignoring_loc(&b) {
            prop_assert!(form == b.canonical(&no_macro), "{} and {}", form, print_eqn(&b));
        }
    }
}
