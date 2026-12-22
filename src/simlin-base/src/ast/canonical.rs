// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The one normal form of an equation: what two spellings of the same
//! equation share ([`CanonicalEqn`], built by [`Expr0::canonical`]).
//!
//! It is what a save is held to, and a caller with a further notion of sameness
//! (what an equation comes to, a table beside it) puts that over this form.
//! [`Expr0::eq_ignoring_loc`] is the narrower question, of what a reader of the
//! text would call the same: names in any case and quotes, and numbers by value.
//!
//! The form is conservative: it identifies two spellings only where they are
//! computed alike. `a + b` and `b + a` are two equations.

use std::fmt;

use crate::ast::{BinaryOp, Expr0, IndexExpr0, Literal, Loc, print_eqn};
use crate::builtins::UntypedBuiltinFn;
use crate::common::{EquationError, RawIdent, canonicalize};
use crate::function::Function;

/// Whether a project has a macro of a (canonical) name, which a call of that name is
/// then of, and not of the builtin.
type IsMacro<'a> = &'a dyn Fn(&str) -> bool;

/// An equation in its canonical form: no source positions, every name its
/// canonical ident, every function its canonical name, every number the one
/// spelling of its value, and one spelling of what has several:
///
/// - a builtin by its own name (`STARTTIME` is `INITIAL_TIME`);
/// - `MODULO(a, b)` as `a mod b` ([`operator_for_call`]);
/// - `PI()` and `INF()` as the numbers that they are ([`constant_for_call`]).
///
/// A call is left as it is written where the project has a macro of its name, and by
/// another name of a builtin where there is a macro of the builtin's own: the two are
/// then two functions. No call inside a subscript is made a number or an operator: an
/// index that is a number is read otherwise than a call there (`x[1e400]` is no
/// element, and `x[INF()]` is worked out).
///
/// Two equations are the same exactly when their canonical forms are equal.
/// `Display` prints the form through [`print_eqn`], for a person to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalEqn(Expr0);

impl CanonicalEqn {
    /// The canonical form of equation text: `Ok(None)` for text with no
    /// tokens, the parse errors for text that does not parse.
    pub fn parse(
        text: &str,
        is_macro: IsMacro,
    ) -> Result<Option<CanonicalEqn>, Vec<EquationError>> {
        Ok(Expr0::new(text)?.map(|expr| expr.canonical(is_macro)))
    }

    /// The canonical tree, for a caller that reads its structure.
    pub fn expr(&self) -> &Expr0 {
        &self.0
    }
}

impl fmt::Display for CanonicalEqn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&print_eqn(&self.0))
    }
}

impl Expr0 {
    /// This equation's canonical form (see [`CanonicalEqn`]).
    pub fn canonical(&self, is_macro: IsMacro) -> CanonicalEqn {
        CanonicalEqn(canonical_expr(self, is_macro, false))
    }
}

/// The binary operator a call is the function-call spelling of, with its two
/// operands (`MODULO(a, b)` is `a mod b`), or the arguments back when the call is no
/// operator's. `func` is the call's canonical name.
pub fn operator_for_call<T>(func: &str, args: Vec<T>) -> Result<(BinaryOp, T, T), Vec<T>> {
    if func != "modulo" {
        return Err(args);
    }
    let [lhs, rhs] = <[T; 2]>::try_from(args)?;
    Ok((BinaryOp::Mod, lhs, rhs))
}

/// The number that a call without arguments is, `PI()` or `INF()`: simlin-engine's
/// `canonical_value_tests` holds this to what a run gives.
pub fn constant_for_call(func: &str, arg_count: usize) -> Option<f64> {
    if arg_count != 0 {
        return None;
    }
    match func {
        "pi" => Some(std::f64::consts::PI),
        "inf" => Some(f64::INFINITY),
        _ => None,
    }
}

/// A number as the one spelling of its value: the shortest decimal that
/// reads back as it, in exponent form when it is very large or very small.
/// Infinity (a literal too large for a number, or `INF()` folded into one) is
/// `Inf` and the NaN literal `NaN`.
fn number(value: f64) -> String {
    let magnitude = value.abs();
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value > 0.0 { "Inf" } else { "-Inf" }.to_string()
    } else if value == 0.0 || (1e-5..1e16).contains(&magnitude) {
        format!("{value}")
    } else {
        format!("{value:e}")
    }
}

fn constant(value: f64) -> Expr0 {
    Expr0::Const(number(value), Literal::new(value), Loc::default())
}

fn canonical_ident(ident: &RawIdent) -> RawIdent {
    RawIdent::new(canonicalize(ident.as_str()).into_owned())
}

fn canonical_expr(expr: &Expr0, is_macro: IsMacro, in_subscript: bool) -> Expr0 {
    let loc = Loc::default();
    let walk = |e: &Expr0| Box::new(canonical_expr(e, is_macro, in_subscript));
    match expr {
        Expr0::Const(_, literal, _) => constant(literal.value()),
        Expr0::Var(ident, _) => Expr0::Var(canonical_ident(ident), loc),
        Expr0::App(UntypedBuiltinFn(func, args), _) => {
            let mut func = canonicalize(func).into_owned();
            let mut args: Vec<Expr0> = args
                .iter()
                .map(|arg| canonical_expr(arg, is_macro, in_subscript))
                .collect();
            if !is_macro(&func) {
                // An alias is its builtin only where no macro takes the
                // builtin's own name: the engine expands that name as the
                // macro, so the two spellings compute different things.
                if let Some(name) = Function::named(&func).map(|f| f.meaning().name())
                    && !is_macro(name)
                {
                    func = name.to_string();
                }
                if !in_subscript {
                    if let Some(value) = constant_for_call(&func, args.len()) {
                        return constant(value);
                    }
                    match operator_for_call(&func, args) {
                        Ok((op, lhs, rhs)) => {
                            return Expr0::Op2(op, Box::new(lhs), Box::new(rhs), loc);
                        }
                        Err(not_an_operator) => args = not_an_operator,
                    }
                }
            }
            Expr0::App(UntypedBuiltinFn(func, args.into()), loc)
        }
        Expr0::Subscript(ident, indices, _) => {
            let index = |e: &Expr0| canonical_expr(e, is_macro, true);
            let indices: Vec<IndexExpr0> = indices
                .iter()
                .map(|i| match i {
                    IndexExpr0::Wildcard(_) => IndexExpr0::Wildcard(loc),
                    IndexExpr0::StarRange(dim, _) => {
                        IndexExpr0::StarRange(canonical_ident(dim), loc)
                    }
                    IndexExpr0::Range(lo, hi, _) => {
                        IndexExpr0::Range(Box::new(index(lo)), Box::new(index(hi)), loc)
                    }
                    IndexExpr0::DimPosition(n, _) => IndexExpr0::DimPosition(*n, loc),
                    IndexExpr0::Expr(e) => IndexExpr0::Expr(index(e)),
                })
                .collect();
            Expr0::Subscript(canonical_ident(ident), indices.into(), loc)
        }
        Expr0::Op1(op, e, _) => Expr0::Op1(*op, walk(e), loc),
        Expr0::Op2(op, l, r, _) => Expr0::Op2(*op, walk(l), walk(r), loc),
        Expr0::If(c, t, f, _) => Expr0::If(walk(c), walk(t), walk(f), loc),
    }
}

#[cfg(test)]
#[path = "canonical_tests.rs"]
mod canonical_tests;
