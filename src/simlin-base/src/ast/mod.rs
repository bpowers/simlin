// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

pub use crate::builtins::Loc;

use crate::builtins::UntypedBuiltinFn;
use crate::common::canonicalize;
use unicode_xid::UnicodeXID;

mod canonical;
mod expr0;
mod latex;
mod literal;

#[cfg(any(test, feature = "test-support"))]
pub use canonical::constant_for_call;
pub use canonical::{CanonicalEqn, operator_for_call};
pub use expr0::{BinaryOp, Expr0, IndexExpr0, UnaryOp};
pub use latex::equation_to_latex;
pub use literal::Literal;

/// Visitors walk Expr ASTs.
pub trait Visitor<T> {
    fn walk_index(&mut self, e: &IndexExpr0) -> T;
    fn walk(&mut self, e: &Expr0) -> T;
}

/// Determine if a child expression needs parentheses given the parent's
/// precedence.
///
/// At equal precedence the operator's ASSOCIATIVITY decides which side must be
/// grouped: it is always the side the parser would NOT have chosen on its own.
///
/// * `^` associates right-to-left (XMILE 3.3.1), so it groups its LEFT child:
///   `(a ^ b) ^ c` must not become `a ^ b ^ c`, which re-parses as `a ^ (b ^ c)`
///   -- `(4^3)^2 = 4096` printed as `4^(3^2) = 262144`.
/// * Every other binary operator associates left-to-right, so it groups its
///   RIGHT child: `a - (b - c)` must not become `a - b - c`.
///
/// The right-child rule applies to `+` and `*` too, not just the obviously
/// non-associative `-` / `/` / `mod`. Floating-point addition and multiplication
/// are NOT associative, so re-printing `a + (b + c)` as `a + b + c` silently
/// reassociates the sum. Only an AST the parser would rebuild identically may go
/// unparenthesized.
fn needs_parens_for_op(parent_op: &BinaryOp, child_op: &BinaryOp, is_right_child: bool) -> bool {
    let parent_prec = parent_op.precedence();
    let child_prec = child_op.precedence();
    if parent_prec > child_prec {
        return true;
    }
    if parent_prec == child_prec {
        return if matches!(parent_op, BinaryOp::Exp) {
            !is_right_child
        } else {
            is_right_child
        };
    }
    false
}

/// Whether `op` is a PREFIX unary operator (as opposed to the postfix `'`).
///
/// A prefix binds looser than `^` and a postfix binds tighter than everything,
/// so the two need opposite parenthesization treatment.
fn is_prefix_unary(op: &UnaryOp) -> bool {
    !matches!(op, UnaryOp::Transpose)
}

/// What the grouping rule asks of a node: what kind it is and, for an operator,
/// which one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NodeShape {
    /// A `Const`, `Var` or `Subscript`: exactly what `parse_postfix` can reach,
    /// which is why a transpose operand of this shape needs no grouping.
    Atom,
    /// A function/builtin call. NOT reachable by `parse_postfix` -- `parse_app`
    /// returns an `App` before `parse_postfix` ever runs -- so `abs(a)'` is a
    /// parse error while `(abs(a))'` is fine.
    Call,
    Op1(UnaryOp),
    Op2(BinaryOp),
    If,
}

/// Parenthesize a child of a unary/binary operator when the operator's
/// precedence, associativity, or the grammar requires it.
///
/// What `print_eqn` writes is read again (a rename, an edit by an equation's parts,
/// the MDL writer), and the invariant is `parse(print(e)) == e` --
/// text that parses to a *different* AST is a silent semantic corruption. Three
/// grammar facts drive the non-precedence cases:
///
/// * **`If` is not an atom.** `parse_expr` accepts it only at the top of an
///   expression; everywhere else it must already be delimited (a paren group, a
///   call argument, a subscript). So an `If` directly under an operator ALWAYS
///   needs parens -- `-if (a) then (1) else (0)` is text `Expr0::new` rejects.
/// * **A prefix unary binds looser than `^`.** `(-a) ^ b` printed bare would
///   re-parse as `-(a ^ b)`: a sign flip, not a parse error.
/// * **The postfix transpose binds tighter than everything.** `(a + b)'` printed
///   bare would transpose only `b`. Its operand must additionally be one of the
///   things `parse_postfix` can reach (see [`NodeShape::Atom`]).
///
/// LaTeX is never read again, and shares the rule so that a reader groups it as the
/// text is grouped: `(a^b)^c` must not render as `a^{b}^{c}`, and `-a^T` reads as
/// negating the transpose.
pub fn paren_if_necessary(
    parent: NodeShape,
    child: NodeShape,
    is_right_child: bool,
    eqn: String,
) -> String {
    if needs_parens(parent, child, is_right_child) {
        format!("({eqn})")
    } else {
        eqn
    }
}

/// Whether `child`, written under `parent` (on its right when
/// `is_right_child`), needs parentheses: the grouping rule every printer
/// applies, and what `equation_view` draws as a group.
pub fn needs_parens(parent: NodeShape, child: NodeShape, is_right_child: bool) -> bool {
    match parent {
        NodeShape::Atom | NodeShape::Call | NodeShape::If => false,
        NodeShape::Op1(UnaryOp::Transpose) => child != NodeShape::Atom,
        NodeShape::Op1(_) => matches!(child, NodeShape::Op2(_) | NodeShape::If),
        NodeShape::Op2(parent_op) => match child {
            NodeShape::Op2(child_op) => needs_parens_for_op(&parent_op, &child_op, is_right_child),
            // Only the BASE of `^` needs it: the exponent is parsed as a full
            // unary expression, so `a ^ -b` already round-trips.
            NodeShape::Op1(child_op) => {
                matches!(parent_op, BinaryOp::Exp) && !is_right_child && is_prefix_unary(&child_op)
            }
            NodeShape::If => true,
            NodeShape::Atom | NodeShape::Call => false,
        },
    }
}

impl Expr0 {
    pub fn shape(&self) -> NodeShape {
        match self {
            Expr0::Const(_, _, _) | Expr0::Var(_, _) | Expr0::Subscript(_, _, _) => NodeShape::Atom,
            Expr0::App(_, _) => NodeShape::Call,
            Expr0::Op1(op, _, _) => NodeShape::Op1(*op),
            Expr0::Op2(op, _, _, _) => NodeShape::Op2(*op),
            Expr0::If(_, _, _, _) => NodeShape::If,
        }
    }
}

/// Check whether a canonicalized identifier needs double-quoting to be
/// re-parseable. Four ways a name fails to be bare-spellable, one per clause below:
///
/// * a character outside XID_Start/XID_Continue (`$`, `⁚`, `/`);
/// * a FIRST character that is not `XID_Start`, even when every character is
///   alphanumeric (`1stock`, a legal quoted XMILE name: bare, the lexer reads
///   the number `1` then the identifier `stock`);
/// * a name the lexer resolves to a KEYWORD instead of an identifier
///   ([`crate::lexer::is_reserved_word`] -- `if`, `mod`, `nan`, ...).  XMILE
///   lets a modeler quote any name, so `"if"` is a legal variable and
///   canonicalization keeps it as `if`; printed bare it re-parses as the `if`
///   of a conditional (`nan` re-parses as the NaN *literal*), which is how a
///   `patch` rename silently rewrote a valid model into an unparseable one
///   (GH #976).  The predicate delegates to the lexer's own table rather than
///   restating it, so printer and lexer cannot disagree about what a keyword
///   is;
/// * a name `Expr0::new` reads as a zero-argument BUILTIN'S CALL
///   ([`crate::builtins::is_0_arity_builtin_fn_ci`] -- `pi`, `inf`, `time`,
///   `dt`, ...).  The lexer reads the bare word as an identifier, but
///   `Expr0::reify_0_arity_builtins` then turns that reference into the call,
///   while the quoted spelling stays a reference to the VARIABLE of that name
///   (`"pi" * r` reads the model's `pi`, `pi * r` the constant).  Printed bare,
///   a reference to such a variable re-parses as the builtin: a rename that
///   reprints `"pi" * r` would silently replace the variable's value with the
///   constant.  The predicate asks the same function the reification asks.
///
///   "Bare is the builtin, quoted is the variable that the model has" is
///   Simlin's own rule, and simlin-compiler's too. XMILE 1.0 has no such variable:
///   quotation marks "are not part of the identifier itself" (section
///   3.2.2.1), and "It is not, for example, possible to have a variable named
///   MIN as this is a reserved function name" (section 2.1). Simlin
///   departs from it for Vensim models, which declare variables of these
///   names (`dt = TIME STEP` in `test/metasd/theil-statistics/Theil_2011.mdl`,
///   `PI = 3.14159` in `test/metasd/industrial-dynamics/IDch15/IDch15d.mdl`);
///   what Vensim does with such a name is unverified against its
///   documentation.
///
/// This is the one place that says which names can be written bare. A second one
/// drifts: a name that begins with a digit is letters and digits all the same.
pub fn needs_quoting(canonical: &str) -> bool {
    !has_plain_letters(canonical)
        || crate::lexer::is_reserved_word(canonical)
        || crate::builtins::is_0_arity_builtin_fn_ci(canonical)
}

/// Whether a name is made of what a name can be made of without quotation marks,
/// whether or not it is a word that means something else in an equation.
pub fn has_plain_letters(canonical: &str) -> bool {
    let mut chars = canonical.chars();
    let starts = |c: char| UnicodeXID::is_xid_start(c) || c == '_';
    let goes_on = |c: char| UnicodeXID::is_xid_continue(c) || c == '_';
    chars.next().is_some_and(starts) && chars.all(goes_on)
}

/// Canonicalize an identifier for display, re-quoting if the canonical form
/// contains characters that can't appear in a bare identifier. The one spelling
/// of a name inside equation text: code composing an equation from names goes
/// through it rather than interpolating a name bare.
///
/// A literal period (one written inside quotes, which the canonical form holds
/// as a sentinel, `common::canonicalize`) is written back as a period inside
/// the quotes, where it reads as literal again: `"a.b"`, never the sentinel
/// character and never the bare path `a.b`. A caller holding a canonical name
/// passes it as it is: `Ident::to_source_repr` would turn the sentinel into a
/// period this function could only read as a module separator.
pub fn print_ident(raw: &str) -> String {
    let canonical = canonicalize(raw);
    if needs_quoting(&canonical) {
        format!(
            "\"{}\"",
            canonical.replace(crate::common::LITERAL_PERIOD_SENTINEL, ".")
        )
    } else {
        canonical.into_owned()
    }
}

#[test]
fn a_name_with_a_literal_period_is_spelled_quoted_with_its_period() {
    for (raw, spelled) in [
        ("\"a.b\"", "\"a.b\""),
        (
            "\"Goal 1.5 for temperature\"",
            "\"goal_1.5_for_temperature\"",
        ),
        // A module path whose last name holds a literal period.
        ("m.\"b.c\"", "\"m\u{00B7}b.c\""),
        // A path is a path, and a plain name is bare.
        ("m.b", "m\u{00B7}b"),
        ("Net Flow", "net_flow"),
    ] {
        assert_eq!(print_ident(raw), spelled, "{raw}");
        // The spelling reads back as the name it spells, from the raw name and
        // from its canonical form alike.
        assert_eq!(canonicalize(spelled), canonicalize(raw), "{raw}");
        assert_eq!(print_ident(&canonicalize(raw)), spelled, "{raw}, canonical");
    }
}

struct PrintVisitor {}

impl Visitor<String> for PrintVisitor {
    fn walk_index(&mut self, expr: &IndexExpr0) -> String {
        match expr {
            IndexExpr0::Wildcard(_) => "*".to_string(),
            IndexExpr0::StarRange(id, _) => {
                format!("*:{}", print_ident(id.as_str()))
            }
            IndexExpr0::Range(l, r, _) => format!("{}:{}", self.walk(l), self.walk(r)),
            IndexExpr0::DimPosition(n, _) => format!("@{n}"),
            IndexExpr0::Expr(e) => self.walk(e),
        }
    }

    fn walk(&mut self, expr: &Expr0) -> String {
        match expr {
            Expr0::Const(s, _, _) => s.clone(),
            Expr0::Var(id, _) => print_ident(id.as_str()),
            Expr0::App(UntypedBuiltinFn(func, args), _) => {
                let args: Vec<String> = args.iter().map(|e| self.walk(e)).collect();
                format!("{}({})", func, args.join(", "))
            }
            Expr0::Subscript(id, args, _) => {
                let args: Vec<String> = args.iter().map(|e| self.walk_index(e)).collect();
                format!("{}[{}]", print_ident(id.as_str()), args.join(", "))
            }
            Expr0::Op1(op, l, _) => {
                // The operand is parenthesized through the shared rule in both
                // arms: the postfix `'` binds tighter than any operator, so a
                // non-atomic operand must be grouped (`(a + b)'`).
                let l = paren_if_necessary(expr.shape(), l.shape(), false, self.walk(l));
                match op {
                    UnaryOp::Transpose => format!("{l}'"),
                    // `not `, NOT `!`: the equation lexer has no `!` rule at all
                    // (GH #913), so the bang form was unparseable text.
                    UnaryOp::Not => format!("not {l}"),
                    UnaryOp::Positive => format!("+{l}"),
                    UnaryOp::Negative => format!("-{l}"),
                }
            }
            Expr0::Op2(op, l, r, _) => {
                let l = paren_if_necessary(expr.shape(), l.shape(), false, self.walk(l));
                let r = paren_if_necessary(expr.shape(), r.shape(), true, self.walk(r));
                let op: &str = match op {
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Exp => "^",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Mod => "mod",
                    BinaryOp::Gt => ">",
                    BinaryOp::Lt => "<",
                    BinaryOp::Gte => ">=",
                    BinaryOp::Lte => "<=",
                    BinaryOp::Eq => "=",
                    // `<>`, NOT `!=`: the lexer produces `Neq` only from `<>`
                    // (GH #913).
                    BinaryOp::Neq => "<>",
                    BinaryOp::And => "&&",
                    BinaryOp::Or => "||",
                };
                format!("{l} {op} {r}")
            }
            Expr0::If(cond, t, f, _) => {
                let cond = self.walk(cond);
                let t = self.walk(t);
                // Brackets here would have a long row of them come back twice as
                // deep as it was, and too deep to be read.
                let is_else_if = matches!(**f, Expr0::If(..));
                let f = self.walk(f);
                let f = if is_else_if { f } else { format!("({f})") };
                format!("if ({cond}) then ({t}) else {f}")
            }
        }
    }
}

pub fn print_eqn(expr: &Expr0) -> String {
    let mut visitor = PrintVisitor {};
    visitor.walk(expr)
}

#[test]
fn test_print_eqn() {
    use crate::common::RawIdent;
    assert_eq!(
        "a + b",
        print_eqn(&Expr0::Op2(
            BinaryOp::Add,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::new(5, 6))),
            Loc::new(0, 7),
        ))
    );
    assert_eq!(
        "a + b * c",
        print_eqn(&Expr0::Op2(
            BinaryOp::Add,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Op2(
                BinaryOp::Mul,
                Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::default())),
                Box::new(Expr0::Var(RawIdent::new_from_str("c"), Loc::default())),
                Loc::default()
            )),
            Loc::new(0, 7),
        ))
    );
    assert_eq!(
        "a * (b + c)",
        print_eqn(&Expr0::Op2(
            BinaryOp::Mul,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Op2(
                BinaryOp::Add,
                Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::default())),
                Box::new(Expr0::Var(RawIdent::new_from_str("c"), Loc::default())),
                Loc::default()
            )),
            Loc::new(0, 7),
        ))
    );
    assert_eq!(
        "a - (b - c)",
        print_eqn(&Expr0::Op2(
            BinaryOp::Sub,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Op2(
                BinaryOp::Sub,
                Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::default())),
                Box::new(Expr0::Var(RawIdent::new_from_str("c"), Loc::default())),
                Loc::default()
            )),
            Loc::new(0, 11),
        ))
    );
    assert_eq!(
        "a / (b / c)",
        print_eqn(&Expr0::Op2(
            BinaryOp::Div,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Op2(
                BinaryOp::Div,
                Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::default())),
                Box::new(Expr0::Var(RawIdent::new_from_str("c"), Loc::default())),
                Loc::default()
            )),
            Loc::new(0, 11),
        ))
    );
    assert_eq!(
        "a mod (b mod c)",
        print_eqn(&Expr0::Op2(
            BinaryOp::Mod,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Box::new(Expr0::Op2(
                BinaryOp::Mod,
                Box::new(Expr0::Var(RawIdent::new_from_str("b"), Loc::default())),
                Box::new(Expr0::Var(RawIdent::new_from_str("c"), Loc::default())),
                Loc::default()
            )),
            Loc::new(0, 15),
        ))
    );
    assert_eq!(
        "-a",
        print_eqn(&Expr0::Op1(
            UnaryOp::Negative,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Loc::new(0, 2),
        ))
    );
    // `not a`, not `!a`: the equation lexer has no `!` rule at all, so the
    // bang form was text `Expr0::new` could never accept (GH #913).
    assert_eq!(
        "not a",
        print_eqn(&Expr0::Op1(
            UnaryOp::Not,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Loc::new(0, 2),
        ))
    );
    assert_eq!(
        "+a",
        print_eqn(&Expr0::Op1(
            UnaryOp::Positive,
            Box::new(Expr0::Var(RawIdent::new_from_str("a"), Loc::new(1, 2))),
            Loc::new(0, 2),
        ))
    );
    assert_eq!(
        "4.7",
        print_eqn(&Expr0::Const(
            "4.7".to_string(),
            Literal::new(4.7),
            Loc::new(0, 3)
        ))
    );
    assert_eq!(
        "lookup(a, 1.0)",
        print_eqn(&Expr0::App(
            UntypedBuiltinFn(
                "lookup".to_string(),
                Box::new([
                    Expr0::Var(RawIdent::new_from_str("a"), Loc::new(7, 8)),
                    Expr0::Const("1.0".to_string(), Literal::new(1.0), Loc::new(10, 13))
                ])
            ),
            Loc::new(0, 14),
        ))
    );
}

/// What `print_eqn` writes has to be read as the tree that it is of, and not only to be
/// read: a text that is another equation is worse than one that is none.
#[cfg(test)]
fn assert_print_reparse_roundtrip(expr: &Expr0, expected_text: &str) {
    let printed = print_eqn(expr);
    assert_eq!(expected_text, printed);
    let reparsed = Expr0::new(&printed)
        .unwrap_or_else(|e| panic!("print_eqn output {printed:?} did not re-parse: {e:?}"))
        .expect("non-empty");
    assert_eq!(
        expr.clone().strip_loc(),
        reparsed.strip_loc(),
        "print_eqn output {printed:?} re-parsed to a DIFFERENT AST"
    );
}

#[cfg(test)]
fn t_var(name: &str) -> Expr0 {
    Expr0::Var(crate::common::RawIdent::new_from_str(name), Loc::default())
}

#[cfg(test)]
fn t_op2(op: BinaryOp, l: Expr0, r: Expr0) -> Expr0 {
    Expr0::Op2(op, Box::new(l), Box::new(r), Loc::default())
}

#[cfg(test)]
fn t_op1(op: UnaryOp, inner: Expr0) -> Expr0 {
    Expr0::Op1(op, Box::new(inner), Loc::default())
}

#[cfg(test)]
fn t_if() -> Expr0 {
    Expr0::If(
        Box::new(t_var("a")),
        Box::new(Expr0::Const(
            "1".to_string(),
            Literal::new(1.0),
            Loc::default(),
        )),
        Box::new(Expr0::Const(
            "0".to_string(),
            Literal::new(0.0),
            Loc::default(),
        )),
        Loc::default(),
    )
}

/// An `If` is not an atom in the equation grammar -- it is only legal at the top
/// of an expression, inside parentheses, or as a call argument -- so an `If`
/// sitting directly under a unary or binary operator must be parenthesized or
/// the printer emits text its own parser rejects (#912's defect class).
#[test]
fn test_print_eqn_parenthesizes_if_under_an_operator() {
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Negative, t_if()),
        "-(if (a) then (1) else (0))",
    );
    assert_print_reparse_roundtrip(
        &t_op2(
            BinaryOp::Add,
            Expr0::Const("1".to_string(), Literal::new(1.0), Loc::default()),
            t_if(),
        ),
        "1 + (if (a) then (1) else (0))",
    );

    // A bare top-level `If`, and an `If` as a call argument, stay unwrapped:
    // both positions already accept it.
    assert_print_reparse_roundtrip(&t_if(), "if (a) then (1) else (0)");
    assert_print_reparse_roundtrip(
        &Expr0::App(
            UntypedBuiltinFn("abs".to_string(), Box::new([t_if()])),
            Loc::default(),
        ),
        "abs(if (a) then (1) else (0))",
    );
}

/// A stacked unary prefix prints unparenthesized (`--a`) and the parser accepts
/// it, so `print_eqn` needs no extra parens there (#912). Pinned because the
/// alternative -- parenthesizing -- would churn every MDL equation the writer
/// emits and move the corpus round-trip ratchets.
#[test]
fn test_print_eqn_stacked_unary_is_unparenthesized_and_reparses() {
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Negative, t_op1(UnaryOp::Negative, t_var("a"))),
        "--a",
    );
}

/// `^` is right-associative and binds tighter than any prefix operator, so the
/// side that needs grouping is the mirror image of the `-`/`/`/`mod` case:
///
///   * a LEFT `^` operand that is itself a `^` needs parens (`(a^b)^c`),
///     while the right one does not (`a ^ b ^ c` already means `a^(b^c)`);
///   * a LEFT operand carrying a prefix needs parens (`(-a) ^ b`), or the text
///     re-parses as `-(a^b)` -- a SIGN FLIP, `(-2)^2 = 4` printed as `-4`;
///   * a RIGHT operand carrying a prefix does not (`a ^ -b` is already correct,
///     the exponent is parsed as a full unary expression).
#[test]
fn test_print_eqn_exponent_associativity_and_unary_base() {
    let a = || t_var("a");
    let b = || t_var("b");
    let c = || t_var("c");

    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, t_op2(BinaryOp::Exp, a(), b()), c()),
        "(a ^ b) ^ c",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, a(), t_op2(BinaryOp::Exp, b(), c())),
        "a ^ b ^ c",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, t_op1(UnaryOp::Negative, a()), b()),
        "(-a) ^ b",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, a(), t_op1(UnaryOp::Negative, b())),
        "a ^ -b",
    );
    // A prefix OUTSIDE the `^` still prints bare (unary binds looser).
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Negative, t_op2(BinaryOp::Exp, a(), b())),
        "-(a ^ b)",
    );
    // A lower-precedence operand of `^` is grouped on either side.
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, t_op2(BinaryOp::Mul, a(), b()), c()),
        "(a * b) ^ c",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Exp, a(), t_op2(BinaryOp::Mul, b(), c())),
        "a ^ (b * c)",
    );
}

/// Floating-point `+` and `*` are NOT associative, so a right-nested sum is a
/// different computation from a left-nested one. Re-printing `a + (b + c)` as
/// the bare `a + b + c` silently reassociates it -- exactly the corruption the
/// AST-equality property (`writer_proptest.rs`) exists to catch.
#[test]
fn test_print_eqn_preserves_right_nested_associative_operators() {
    let a = || t_var("a");
    let b = || t_var("b");
    let c = || t_var("c");

    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Add, a(), t_op2(BinaryOp::Add, b(), c())),
        "a + (b + c)",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Mul, a(), t_op2(BinaryOp::Mul, b(), c())),
        "a * (b * c)",
    );
    // The left-nested (parser-natural) shape still prints bare.
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Add, t_op2(BinaryOp::Add, a(), b()), c()),
        "a + b + c",
    );
    assert_print_reparse_roundtrip(
        &t_op2(BinaryOp::Mul, t_op2(BinaryOp::Mul, a(), b()), c()),
        "a * b * c",
    );
}

/// GH #913: the printer must spell operators the way the lexer reads them.
/// The equation lexer has no `!` rule at all (only the `not` keyword, and only
/// `<>` for inequality), so `!a` / `a != b` were unconditionally unparseable.
#[test]
fn test_print_eqn_not_and_neq_use_lexable_spellings() {
    assert_print_reparse_roundtrip(&t_op1(UnaryOp::Not, t_var("a")), "not a");
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Not, t_op1(UnaryOp::Not, t_var("a"))),
        "not not a",
    );
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Not, t_op2(BinaryOp::Gt, t_var("a"), t_var("b"))),
        "not (a > b)",
    );
    assert_print_reparse_roundtrip(&t_op2(BinaryOp::Neq, t_var("a"), t_var("b")), "a <> b");
}

/// GH #913: the postfix transpose arm bypassed `paren_if_necessary` entirely, so
/// `Op1(Transpose, a + b)` printed `a + b'` -- transposing only `b`. Transpose
/// binds tighter than every infix and prefix operator, so any non-atomic operand
/// must be grouped.
#[test]
fn test_print_eqn_parenthesizes_transpose_operand() {
    assert_print_reparse_roundtrip(
        &t_op1(
            UnaryOp::Transpose,
            t_op2(BinaryOp::Add, t_var("a"), t_var("b")),
        ),
        "(a + b)'",
    );
    assert_print_reparse_roundtrip(
        &t_op1(UnaryOp::Transpose, t_op1(UnaryOp::Negative, t_var("a"))),
        "(-a)'",
    );
    // A CALL operand needs parens for a different reason than precedence:
    // `parse_app` returns the `App` before `parse_postfix` runs, so `abs(a)'` is
    // a hard parse error (pinned by `test_illegal_transpose_on_function_result`)
    // while `(abs(a))'` re-parses to the same AST.
    assert_print_reparse_roundtrip(
        &t_op1(
            UnaryOp::Transpose,
            Expr0::App(
                UntypedBuiltinFn("abs".to_string(), Box::new([t_var("a")])),
                Loc::default(),
            ),
        ),
        "(abs(a))'",
    );
    // A bare identifier operand still prints without parens.
    assert_print_reparse_roundtrip(&t_op1(UnaryOp::Transpose, t_var("a")), "a'");
}

#[test]
fn test_print_eqn_quotes_special_identifiers() {
    use crate::common::RawIdent;

    // Identifiers with characters that aren't valid in bare identifiers
    // must be wrapped in double quotes so the output is re-parseable.
    assert_eq!(
        "\"$⁚made⁚x→y\"",
        print_eqn(&Expr0::Var(
            RawIdent::new_from_str("\"$⁚made⁚x→y\""),
            Loc::default(),
        ))
    );

    // Normal identifiers should NOT be quoted
    assert_eq!(
        "population",
        print_eqn(&Expr0::Var(
            RawIdent::new_from_str("population"),
            Loc::default(),
        ))
    );

    // Identifiers with slashes (from quoted Vensim names) need re-quoting
    assert_eq!(
        "\"a/d\"",
        print_eqn(&Expr0::Var(
            RawIdent::new_from_str("\"a/d\""),
            Loc::default(),
        ))
    );
}

#[cfg(test)]
mod expr0_strategy;

#[cfg(test)]
mod print_eqn_proptest;
