// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use crate::ast::literal::Literal;
use crate::builtins::{Loc, UntypedBuiltinFn};
use crate::common::{EquationError, RawIdent};
use crate::parse::{AsWritten, Ast, Node, NodeId, ParseError, parse};
use std::result::Result as StdResult;

#[derive(Debug, PartialEq, Eq, Hash, Copy, Clone)]
pub enum UnaryOp {
    Positive,
    Negative,
    Not,
    Transpose,
}

/// BinaryOp enumerates the different operators supported in
/// system dynamics equations.
#[derive(Debug, PartialEq, Eq, Hash, Copy, Clone)]
pub enum BinaryOp {
    Add,
    Sub,
    Exp,
    Mul,
    Div,
    Mod,
    Gt,
    Lt,
    Gte,
    Lte,
    Eq,
    Neq,
    And,
    Or,
}

impl BinaryOp {
    /// higher the precedence, the tighter the binding.
    /// e.g. Mul.precedence() > Add.precedence()
    ///
    /// This is the XMILE 3.3.1 table (which is also Vensim's). The parser
    /// (`crate::parse`) goes by it, and so do the printers (`ast::print_eqn`,
    /// `mdl::writer`) when they decide what to put in parentheses. Every operator
    /// here is left-associative EXCEPT `Exp`, which is right-to-left; each of them
    /// special-cases that rather than encoding it in the table.
    pub const fn precedence(self) -> u8 {
        match self {
            BinaryOp::Or => 1,
            BinaryOp::And => 2,
            BinaryOp::Eq => 3,
            BinaryOp::Neq => 3,
            BinaryOp::Gt => 4,
            BinaryOp::Lt => 4,
            BinaryOp::Gte => 4,
            BinaryOp::Lte => 4,
            BinaryOp::Add => 5,
            BinaryOp::Sub => 5,
            BinaryOp::Mul => 6,
            BinaryOp::Div => 6,
            BinaryOp::Mod => 6,
            BinaryOp::Exp => 7,
        }
    }
}

/// Expr0 represents a parsed equation, before any calls to
/// builtin functions have been checked/resolved.
///
/// `==` compares where each part is in the text too; whether two say one thing is
/// [`Expr0::eq_ignoring_loc`].
#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum Expr0 {
    Const(String, Literal, Loc),
    Var(RawIdent, Loc),
    App(UntypedBuiltinFn<Expr0>, Loc),
    /// The index list is a `Box<[_]>` for the reason `UntypedBuiltinFn`'s
    /// argument list is: exact capacity, fixed at parse time.
    Subscript(RawIdent, Box<[IndexExpr0]>, Loc),
    Op1(UnaryOp, Box<Expr0>, Loc),
    Op2(BinaryOp, Box<Expr0>, Box<Expr0>, Loc),
    If(Box<Expr0>, Box<Expr0>, Box<Expr0>, Loc),
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum IndexExpr0 {
    Wildcard(Loc),
    StarRange(RawIdent, Loc),
    /// The bounds are boxed so that this one variant does not make every
    /// `IndexExpr0` two `Expr0`s wide: a range is the rare index form, and
    /// every subscript pays the enum's width per index.
    Range(Box<Expr0>, Box<Expr0>, Loc),
    DimPosition(u32, Loc),
    Expr(Expr0),
}

impl IndexExpr0 {
    /// The [`Expr0::eq_ignoring_loc`] twin for one subscript index.
    pub(crate) fn eq_ignoring_loc(&self, other: &IndexExpr0) -> bool {
        match (self, other) {
            (IndexExpr0::Wildcard(_), IndexExpr0::Wildcard(_)) => true,
            (IndexExpr0::StarRange(l, _), IndexExpr0::StarRange(r, _)) => same_name(l, r),
            (IndexExpr0::Range(ll, lr, _), IndexExpr0::Range(rl, rr, _)) => {
                ll.eq_ignoring_loc(rl) && lr.eq_ignoring_loc(rr)
            }
            (IndexExpr0::DimPosition(l, _), IndexExpr0::DimPosition(r, _)) => l == r,
            (IndexExpr0::Expr(l), IndexExpr0::Expr(r)) => l.eq_ignoring_loc(r),
            _ => false,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn strip_loc(self) -> Self {
        let loc = Loc::default();
        match self {
            IndexExpr0::Wildcard(_loc) => IndexExpr0::Wildcard(loc),
            IndexExpr0::StarRange(d, _loc) => IndexExpr0::StarRange(d, loc),
            IndexExpr0::Range(l, r, _loc) => {
                IndexExpr0::Range(Box::new(l.strip_loc()), Box::new(r.strip_loc()), loc)
            }
            IndexExpr0::DimPosition(n, _loc) => IndexExpr0::DimPosition(n, loc),
            IndexExpr0::Expr(e) => IndexExpr0::Expr(e.strip_loc()),
        }
    }
}

impl Expr0 {
    /// Reads an equation; `None` of one with nothing in it.
    ///
    /// A name of a builtin that takes no arguments (`pi`, `time`) is a call of it,
    /// where it is not in quotes.
    pub fn new(eqn: &str) -> StdResult<Option<Expr0>, Vec<EquationError>> {
        let mut ast = Ast::default();
        let root = parse(eqn, &mut AsWritten, &mut ast);
        let read = root.and_then(|root| root.map(|root| from_tree(eqn, &ast, root)).transpose());
        read.map_err(|wrong| vec![wrong.into()])
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn strip_loc(self) -> Self {
        let loc = Loc::default();
        match self {
            Expr0::Const(s, n, _loc) => Expr0::Const(s, n, loc),
            Expr0::Var(v, _loc) => Expr0::Var(v, loc),
            Expr0::App(UntypedBuiltinFn(builtin, args), _loc) => Expr0::App(
                UntypedBuiltinFn(
                    builtin,
                    args.into_iter().map(|arg| arg.strip_loc()).collect(),
                ),
                loc,
            ),
            Expr0::Subscript(off, subscripts, _) => {
                let subscripts = subscripts
                    .into_iter()
                    .map(|expr| expr.strip_loc())
                    .collect();
                Expr0::Subscript(off, subscripts, loc)
            }
            Expr0::Op1(op, r, _loc) => Expr0::Op1(op, Box::new(r.strip_loc()), loc),
            Expr0::Op2(op, l, r, _loc) => {
                Expr0::Op2(op, Box::new(l.strip_loc()), Box::new(r.strip_loc()), loc)
            }
            Expr0::If(cond, t, f, _loc) => Expr0::If(
                Box::new(cond.strip_loc()),
                Box::new(t.strip_loc()),
                Box::new(f.strip_loc()),
                loc,
            ),
        }
    }

    /// Whether two say the same thing, however each is spelled and wherever it is
    /// written: a name by its canonical one, and a number by its value.
    pub fn eq_ignoring_loc(&self, other: &Expr0) -> bool {
        match (self, other) {
            (Expr0::Const(_, ln, _), Expr0::Const(_, rn, _)) => ln == rn,
            (Expr0::Var(l, _), Expr0::Var(r, _)) => same_name(l, r),
            (
                Expr0::App(UntypedBuiltinFn(lf, largs), _),
                Expr0::App(UntypedBuiltinFn(rf, rargs), _),
            ) => {
                crate::common::canonicalize(lf) == crate::common::canonicalize(rf)
                    && largs.len() == rargs.len()
                    && largs.iter().zip(rargs).all(|(l, r)| l.eq_ignoring_loc(r))
            }
            (Expr0::Subscript(lid, lidx, _), Expr0::Subscript(rid, ridx, _)) => {
                same_name(lid, rid)
                    && lidx.len() == ridx.len()
                    && lidx.iter().zip(ridx).all(|(l, r)| l.eq_ignoring_loc(r))
            }
            (Expr0::Op1(lop, l, _), Expr0::Op1(rop, r, _)) => lop == rop && l.eq_ignoring_loc(r),
            (Expr0::Op2(lop, ll, lr, _), Expr0::Op2(rop, rl, rr, _)) => {
                lop == rop && ll.eq_ignoring_loc(rl) && lr.eq_ignoring_loc(rr)
            }
            (Expr0::If(lc, lt, lf, _), Expr0::If(rc, rt, rf, _)) => {
                lc.eq_ignoring_loc(rc) && lt.eq_ignoring_loc(rt) && lf.eq_ignoring_loc(rf)
            }
            _ => false,
        }
    }

    pub fn get_loc(&self) -> Loc {
        match self {
            Expr0::Const(_, _, loc) => *loc,
            Expr0::Var(_, loc) => *loc,
            Expr0::App(_, loc) => *loc,
            Expr0::Subscript(_, _, loc) => *loc,
            Expr0::Op1(_, _, loc) => *loc,
            Expr0::Op2(_, _, _, loc) => *loc,
            Expr0::If(_, _, _, loc) => *loc,
        }
    }
}

/// The most operators that a tree may have one below another: in a chain of them, as
/// `a + b + c` is, each has all those before it below it. All that is done with an
/// [`Expr0`] follows it on the stack, down to letting go of it, where simlin-compiler
/// goes through the terms of a chain one after another.
pub const TALLEST: u32 = 1000;

/// What the tree of `eqn` says. Each node is made after those that it is over, so
/// nothing here goes as deep as the tree does.
fn from_tree(eqn: &str, ast: &Ast<&str>, root: NodeId) -> StdResult<Expr0, ParseError> {
    let mut made = Made(Vec::with_capacity(ast.ids().len()));
    for n in ast.ids() {
        let span = ast.span(n);
        let loc = Loc::from(span);
        let mut below = None;
        let mut one = |n| made.take(n, &mut below);
        let node = match ast.node(n) {
            Node::Star => IndexExpr0::Wildcard(loc),
            Node::StarOf(name) => IndexExpr0::StarRange(RawIdent::new_from_str(name), loc),
            Node::Position(at) => IndexExpr0::DimPosition(at, loc),
            Node::Range(a, b) => IndexExpr0::Range(one(a), one(b), loc),
            Node::Index(name, subscripts) => {
                let subscripts = ast.list(subscripts).iter();
                let subscripts = subscripts.map(|&n| made.take_index(n, &mut below));
                let name = RawIdent::new_from_str(name);
                IndexExpr0::Expr(Expr0::Subscript(name, subscripts.collect(), loc))
            }
            node => IndexExpr0::Expr(match node {
                Node::Number(v) => {
                    let written = match v.is_nan() {
                        true => "NaN",
                        false => &eqn[span.start as usize..span.end as usize],
                    };
                    Expr0::Const(written.to_string(), Literal::new(v), loc)
                }
                Node::Name(name) => Expr0::Var(RawIdent::new_from_str(name), loc),
                Node::Call(name, args) => {
                    let args = ast.list(args).iter().map(|&n| *one(n)).collect();
                    Expr0::App(UntypedBuiltinFn(name.to_lowercase(), args), loc)
                }
                Node::Negate(a) => Expr0::Op1(UnaryOp::Negative, one(a), loc),
                Node::Plus(a) => Expr0::Op1(UnaryOp::Positive, one(a), loc),
                Node::Not(a) => Expr0::Op1(UnaryOp::Not, one(a), loc),
                Node::Transpose(a) => Expr0::Op1(UnaryOp::Transpose, one(a), loc),
                Node::Binary(op, a, b) => Expr0::Op2(op, one(a), one(b), loc),
                Node::If(c, t, f) => Expr0::If(one(c), one(t), one(f), loc),
                _ => unreachable!("`parse` makes no list, and the rest are above"),
            }),
        };
        let height = below.map_or(0, |below| below + 1);
        if height > TALLEST {
            return Err(ParseError {
                span,
                message: "this is too long for one expression",
                is_unfinished: false,
            });
        }
        made.0.push(Some((node, height)));
    }
    Ok(*made.take(root, &mut None))
}

/// What the nodes of a tree say, each until the one that it is in takes it, with how
/// many there are below it.
struct Made(Vec<Option<(IndexExpr0, u32)>>);

impl Made {
    fn take_index(&mut self, n: NodeId, below: &mut Option<u32>) -> IndexExpr0 {
        let (made, height) = self.0[n as usize].take().expect("a node is in one other");
        *below = (*below).max(Some(height));
        made
    }

    fn take(&mut self, n: NodeId, below: &mut Option<u32>) -> Box<Expr0> {
        match self.take_index(n, below) {
            IndexExpr0::Expr(e) => Box::new(e),
            _ => unreachable!("only a subscript is anything else"),
        }
    }
}

/// Whether two names are one name to the engine, which resolves a name by its
/// canonical ident. `canonicalize` borrows a name that is already canonical,
/// so the common case allocates nothing.
fn same_name(l: &RawIdent, r: &RawIdent) -> bool {
    l == r || crate::common::canonicalize(l.as_str()) == crate::common::canonicalize(r.as_str())
}

impl Default for Expr0 {
    fn default() -> Self {
        Expr0::Const("0.0".to_string(), Literal::new(0.0), Loc::default())
    }
}

#[test]
fn test_parse() {
    use crate::ast;
    use crate::ast::BinaryOp::*;
    use Expr0::*;

    let if1 = Box::new(If(
        Box::new(Const("1".to_string(), Literal::new(1.0), Loc::default())),
        Box::new(Const("2".to_string(), Literal::new(2.0), Loc::default())),
        Box::new(Const("3".to_string(), Literal::new(3.0), Loc::default())),
        Loc::default(),
    ));

    let if2 = Box::new(If(
        Box::new(Op2(
            Eq,
            Box::new(Var(RawIdent::new_from_str("blerg"), Loc::default())),
            Box::new(Var(RawIdent::new_from_str("foo"), Loc::default())),
            Loc::default(),
        )),
        Box::new(Const("2".to_string(), Literal::new(2.0), Loc::default())),
        Box::new(Const("3".to_string(), Literal::new(3.0), Loc::default())),
        Loc::default(),
    ));

    let if3 = Box::new(If(
        Box::new(Op2(
            Eq,
            Box::new(Var(RawIdent::new_from_str("quotient"), Loc::default())),
            Box::new(Var(
                RawIdent::new_from_str("quotient_target"),
                Loc::default(),
            )),
            Loc::default(),
        )),
        Box::new(Const("1".to_string(), Literal::new(1.0), Loc::default())),
        Box::new(Const("0".to_string(), Literal::new(0.0), Loc::default())),
        Loc::default(),
    ));

    let if4 = Box::new(If(
        Box::new(Op2(
            And,
            Box::new(Var(RawIdent::new_from_str("true_input"), Loc::default())),
            Box::new(Var(RawIdent::new_from_str("false_input"), Loc::default())),
            Loc::default(),
        )),
        Box::new(Const("1".to_string(), Literal::new(1.0), Loc::default())),
        Box::new(Const("0".to_string(), Literal::new(0.0), Loc::default())),
        Loc::default(),
    ));

    let quoting_eq = Box::new(Op2(
        Eq,
        Box::new(Var(RawIdent::new_from_str("\"oh dear\""), Loc::default())), // Quoted identifier with quotes
        Box::new(Var(RawIdent::new_from_str("oh_dear"), Loc::default())),
        Loc::default(),
    ));

    let subscript1 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([IndexExpr0::Expr(Const(
            "1".to_owned(),
            Literal::new(1.0),
            Loc::default(),
        ))]),
        Loc::default(),
    ));
    let subscript2 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([
            IndexExpr0::Expr(Const("2".to_owned(), Literal::new(2.0), Loc::default())),
            IndexExpr0::Expr(App(
                UntypedBuiltinFn(
                    "int".to_owned(),
                    Box::new([Var(RawIdent::new_from_str("b"), Loc::default())]),
                ),
                Loc::default(),
            )),
        ]),
        Loc::default(),
    ));

    let subscript3 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([
            IndexExpr0::Wildcard(Loc::default()),
            IndexExpr0::Wildcard(Loc::default()),
        ]),
        Loc::default(),
    ));

    let subscript4 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([IndexExpr0::StarRange(
            RawIdent::new_from_str("d"),
            Loc::default(),
        )]),
        Loc::default(),
    ));

    let subscript5 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([IndexExpr0::Range(
            Box::new(Const("1".to_owned(), Literal::new(1.0), Loc::default())),
            Box::new(Const("2".to_owned(), Literal::new(2.0), Loc::default())),
            Loc::default(),
        )]),
        Loc::default(),
    ));

    let subscript6 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([IndexExpr0::Range(
            Box::new(Var(RawIdent::new_from_str("l"), Loc::default())),
            Box::new(Var(RawIdent::new_from_str("r"), Loc::default())),
            Loc::default(),
        )]),
        Loc::default(),
    ));

    let dimension_pos1 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([IndexExpr0::DimPosition(1, Loc::default())]),
        Loc::default(),
    ));

    let dimension_pos2 = Box::new(Subscript(
        RawIdent::new_from_str("a"),
        Box::new([
            IndexExpr0::Expr(Var(RawIdent::new_from_str("DimM"), Loc::default())),
            IndexExpr0::DimPosition(1, Loc::default()),
            IndexExpr0::DimPosition(2, Loc::default()),
        ]),
        Loc::default(),
    ));

    let time1 = Box::new(App(
        UntypedBuiltinFn("time".to_owned(), Box::new([])),
        Loc::default(),
    ));

    let time2 = Box::new(Subscript(
        RawIdent::new_from_str("aux"),
        Box::new([IndexExpr0::Expr(Op2(
            BinaryOp::Add,
            Box::new(App(
                UntypedBuiltinFn(
                    "int".to_owned(),
                    Box::new([Op2(
                        BinaryOp::Mod,
                        Box::new(App(
                            UntypedBuiltinFn("time".to_owned(), Box::new([])),
                            Loc::default(),
                        )),
                        Box::new(Const("5".to_owned(), Literal::new(5.0), Loc::default())),
                        Loc::default(),
                    )]),
                ),
                Loc::default(),
            )),
            Box::new(Const("1".to_owned(), Literal::new(1.0), Loc::default())),
            Loc::default(),
        ))]),
        Loc::default(),
    ));

    // Test cases for transpose operator
    let transpose1 = Box::new(Op1(
        UnaryOp::Transpose,
        Box::new(Var(RawIdent::new_from_str("a"), Loc::default())),
        Loc::default(),
    ));

    let transpose2 = Box::new(Op1(
        UnaryOp::Transpose,
        Box::new(Subscript(
            RawIdent::new_from_str("matrix"),
            Box::new([
                IndexExpr0::Wildcard(Loc::default()),
                IndexExpr0::Expr(Const("1".to_owned(), Literal::new(1.0), Loc::default())),
            ]),
            Loc::default(),
        )),
        Loc::default(),
    ));

    let transpose3 = Box::new(Op2(
        BinaryOp::Mul,
        Box::new(Op1(
            UnaryOp::Transpose,
            Box::new(Var(RawIdent::new_from_str("a"), Loc::default())),
            Loc::default(),
        )),
        Box::new(Var(RawIdent::new_from_str("b"), Loc::default())),
        Loc::default(),
    ));

    let cases = [
        (
            "aux[INT(TIME MOD 5) + 1]",
            time2,
            "aux[int(time() mod 5) + 1]",
        ),
        ("if 1 then 2 else 3", if1, "if (1) then (2) else (3)"),
        (
            "if blerg = foo then 2 else 3",
            if2,
            "if (blerg = foo) then (2) else (3)",
        ),
        (
            "IF quotient = quotient_target THEN 1 ELSE 0",
            if3.clone(),
            "if (quotient = quotient_target) then (1) else (0)",
        ),
        (
            "(IF quotient = quotient_target THEN 1 ELSE 0)",
            if3,
            "if (quotient = quotient_target) then (1) else (0)",
        ),
        (
            "( IF true_input and false_input THEN 1 ELSE 0 )",
            if4.clone(),
            "if (true_input && false_input) then (1) else (0)",
        ),
        (
            "( IF true_input && false_input THEN 1 ELSE 0 )",
            if4,
            "if (true_input && false_input) then (1) else (0)",
        ),
        ("\"oh dear\" = oh_dear", quoting_eq, "oh_dear = oh_dear"),
        ("a[1]", subscript1, "a[1]"),
        ("a[2, INT(b)]", subscript2, "a[2, int(b)]"),
        ("time", time1, "time()"),
        ("a[*, *]", subscript3, "a[*, *]"),
        ("a[*:d]", subscript4, "a[*:d]"),
        ("a[1:2]", subscript5, "a[1:2]"),
        ("a[l:r]", subscript6, "a[l:r]"),
        ("a'", transpose1, "a'"),
        ("matrix[*, 1]'", transpose2, "matrix[*, 1]'"),
        ("a' * b", transpose3, "a' * b"),
        ("a[@1]", dimension_pos1, "a[@1]"),
        ("a[DimM, @1, @2]", dimension_pos2, "a[dimm, @1, @2]"),
    ];

    for case in cases.iter() {
        let eqn = case.0;
        let ast = Expr0::new(eqn).unwrap();
        assert!(ast.is_some());
        let ast = ast.unwrap().strip_loc();
        assert_eq!(&*case.1, &ast);
        let printed = ast::print_eqn(&ast);
        assert_eq!(case.2, &printed);
    }

    let ast = Expr0::new("NAN").unwrap();
    assert!(ast.is_some());
    let ast = ast.unwrap();
    assert!(matches!(&ast, Expr0::Const(_, _, _)));
    if let Expr0::Const(id, n, _) = &ast {
        assert_eq!("NaN", id);
        assert!(n.value().is_nan());
    }
    let printed = ast::print_eqn(&ast);
    assert_eq!("NaN", &printed);
}

#[test]
fn test_dimension_position() {
    use crate::ast;

    // Test valid dimension positions
    let result = Expr0::new("a[@1]");
    assert!(result.is_ok());
    let ast = result.unwrap().unwrap();
    let printed = ast::print_eqn(&ast);
    assert_eq!("a[@1]", &printed);

    // Test multiple dimension positions
    let result = Expr0::new("a[@3, @2, @1]");
    assert!(result.is_ok());
    let ast = result.unwrap().unwrap();
    let printed = ast::print_eqn(&ast);
    assert_eq!("a[@3, @2, @1]", &printed);

    // Test mixed subscripts
    let result = Expr0::new("a[i, @1, j]");
    assert!(result.is_ok());
    let ast = result.unwrap().unwrap();
    let printed = ast::print_eqn(&ast);
    assert_eq!("a[i, @1, j]", &printed);

    // Test large dimension position
    let result = Expr0::new("a[@100]");
    assert!(result.is_ok());
    let ast = result.unwrap().unwrap();
    let printed = ast::print_eqn(&ast);
    assert_eq!("a[@100]", &printed);

    // Test that @0 parses correctly (validation happens at a later stage)
    let result = Expr0::new("a[@0]");
    assert!(result.is_ok());
    let ast = result.unwrap().unwrap();
    let printed = ast::print_eqn(&ast);
    assert_eq!("a[@0]", &printed);
}

#[test]
fn test_safediv_operator() {
    use crate::ast;
    use Expr0::*;

    // a // b should parse as safediv(a, b)
    let safediv1 = Box::new(App(
        UntypedBuiltinFn(
            "safediv".to_owned(),
            Box::new([
                Var(RawIdent::new_from_str("a"), Loc::default()),
                Var(RawIdent::new_from_str("b"), Loc::default()),
            ]),
        ),
        Loc::default(),
    ));

    // 1 // 2 should parse as safediv(1, 2)
    let safediv2 = Box::new(App(
        UntypedBuiltinFn(
            "safediv".to_owned(),
            Box::new([
                Const("1".to_owned(), Literal::new(1.0), Loc::default()),
                Const("2".to_owned(), Literal::new(2.0), Loc::default()),
            ]),
        ),
        Loc::default(),
    ));

    // a * b // c should be safediv(a * b, c) because // has same precedence as * and is left-associative
    let safediv3 = Box::new(App(
        UntypedBuiltinFn(
            "safediv".to_owned(),
            Box::new([
                Op2(
                    BinaryOp::Mul,
                    Box::new(Var(RawIdent::new_from_str("a"), Loc::default())),
                    Box::new(Var(RawIdent::new_from_str("b"), Loc::default())),
                    Loc::default(),
                ),
                Var(RawIdent::new_from_str("c"), Loc::default()),
            ]),
        ),
        Loc::default(),
    ));

    // a + b // c should be a + safediv(b, c) because // binds tighter than +
    let safediv4 = Box::new(Op2(
        BinaryOp::Add,
        Box::new(Var(RawIdent::new_from_str("a"), Loc::default())),
        Box::new(App(
            UntypedBuiltinFn(
                "safediv".to_owned(),
                Box::new([
                    Var(RawIdent::new_from_str("b"), Loc::default()),
                    Var(RawIdent::new_from_str("c"), Loc::default()),
                ]),
            ),
            Loc::default(),
        )),
        Loc::default(),
    ));

    let cases = [
        ("a // b", safediv1, "safediv(a, b)"),
        ("1 // 2", safediv2, "safediv(1, 2)"),
        ("a * b // c", safediv3, "safediv(a * b, c)"),
        ("a + b // c", safediv4, "a + safediv(b, c)"),
    ];

    for case in cases.iter() {
        let eqn = case.0;
        let ast = Expr0::new(eqn).unwrap();
        assert!(ast.is_some(), "Failed to parse: {}", eqn);
        let ast = ast.unwrap().strip_loc();
        assert_eq!(&*case.1, &ast, "AST mismatch for: {}", eqn);
        let printed = ast::print_eqn(&ast);
        assert_eq!(case.2, &printed, "Print mismatch for: {}", eqn);
    }
}

/// The text that each node of an equation is of. The brackets around one are not of
/// it, and an operation starts where its first operand does.
#[test]
fn each_node_says_where_in_the_text_it_is() {
    for (text, parts) in [
        ("a + (bc)", &["a + (bc)", "a", "bc"][..]),
        ("(a) + bc", &["a) + bc", "a", "bc"]),
        ("-(a ^ 2)", &["-(a ^ 2)", "a ^ 2"]),
        ("max(a, b) ", &["max(a, b)"]),
        ("x[1, b]'", &["x[1, b]'", "x[1, b]"]),
        ("{no} \u{e9}t\u{e9} // 2", &["\u{e9}t\u{e9} // 2"]),
        (
            "if a then b else (c)",
            &["if a then b else (c)", "a", "b", "c"],
        ),
    ] {
        let top = Expr0::new(text).unwrap().unwrap();
        let mut found = vec![top.get_loc()];
        match &top {
            Expr0::Op1(_, a, _) => found.push(a.get_loc()),
            Expr0::Op2(_, a, b, _) => found.extend([a.get_loc(), b.get_loc()]),
            Expr0::If(c, t, f, _) => found.extend([c, t, f].map(|e| e.get_loc())),
            _ => {}
        }
        let found: Vec<&str> = found
            .iter()
            .map(|loc| &text[loc.start as usize..loc.end as usize])
            .collect();
        assert_eq!(found, parts, "{text}");
    }
}

/// Whether an equation is the same again when it is printed and read.
#[cfg(test)]
fn is_read_back(equation: &Expr0) {
    let printed = crate::ast::print_eqn(equation);
    let again = Expr0::new(&printed);
    let again = again.unwrap_or_else(|wrong| panic!("{wrong:?}: {printed}"));
    let again = again.expect("it is there");
    assert_eq!(again.strip_loc(), equation.clone().strip_loc());
}

/// What is too deep or too tall is refused before it is followed any further, and
/// what is not goes through all that is done with a tree: these would overflow
/// any stack.
#[test]
fn what_is_too_deep_is_said() {
    use crate::parse::{DEEPEST, on_a_small_stack};
    on_a_small_stack(|| {
        let refused = |text: &str, why: &str| {
            let wrong = Expr0::new(text).expect_err("it is too large").remove(0);
            assert_eq!(wrong.details.as_deref(), Some(why));
        };
        for (open, close) in [
            ("(", ")"),
            ("-", ""),
            ("not ", ""),
            ("2 ^ ", ""),
            ("abs(", ")"),
            ("max(1, ", ")"),
            ("x[", "]"),
            ("if a then b else ", ""),
            ("if a then b else (", ")"),
            ("if ", " then 1 else 2"),
            ("(1 + abs(", "))"),
        ] {
            let of = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
            refused(&of(100_000), "this is nested too deeply");
            // The deepest that is read, however many levels each of these is.
            let least = DEEPEST as usize / 3;
            let mut counts = (least..=DEEPEST as usize).rev();
            let deepest = counts.find_map(|n| Expr0::new(&of(n)).ok().flatten());
            let deepest = deepest.unwrap_or_else(|| panic!("{least} of '{open}'"));
            assert!(!crate::ast::print_eqn(&deepest.clone()).is_empty());
            is_read_back(&Expr0::new(&of(least)).unwrap().unwrap());
        }
        for operator in ["+", "-", "*", "/", "//", "mod", "and", "or", "=", "<"] {
            let of = |n: u32| format!("{}a", format!("a {operator} ").repeat(n as usize));
            // Each `//` is a call in the one after it.
            let (most, why) = match operator {
                "//" => (DEEPEST - 1, "this is nested too deeply"),
                _ => (TALLEST, "this is too long for one expression"),
            };
            refused(&of(100_000), why);
            refused(&of(most + 1), why);
            is_read_back(&Expr0::new(&of(most)).expect(operator).unwrap());
        }
        assert!(Expr0::new(&format!("a{}", "'".repeat(100_000))).is_err());
        // The two add up along a way to a leaf, and side by side they do not.
        let half = "a + ".repeat(TALLEST as usize / 2);
        assert!(Expr0::new(&format!("({half}a) + {half}a")).is_err());
        assert!(Expr0::new(&format!("a + ({half}a) + f({half}a)")).is_ok());
    });
}

#[test]
fn test_parse_failures() {
    let failures = &[
        "(",
        "(3",
        "3 +",
        "3 *",
        "(3 +)",
        "call(a,",
        "call(a,1+",
        "if if",
        "if 1 then",
        "if then",
        "if 1 then 2 else",
        "a[*:2]",
        "a[2:*]",
        "a[b:*]",
        "a[*:]",
        "a[3:]",
    ];

    for case in failures {
        let err = Expr0::new(case).unwrap_err();
        assert!(!err.is_empty());
    }
}
