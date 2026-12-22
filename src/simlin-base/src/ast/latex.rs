// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An equation as LaTeX.

use super::{BinaryOp, Expr0, IndexExpr0, Literal, UnaryOp, UntypedBuiltinFn, paren_if_necessary};
use crate::common::canonicalize;

/// An equation as LaTeX, its names canonical; `None` for a text that is no
/// equation, or is empty.
///
/// `annotate` gives every node a `\htmlData{eqnloc=…}` of its place in the text,
/// so that a click in the rendered equation finds its source. To render those
/// takes KaTeX's `trust` option, scoped to `\htmlData`.
pub fn equation_to_latex(text: &str, annotate: bool) -> Option<String> {
    let expr = Expr0::new(text).ok()??;
    Some(render(&expr, annotate))
}

/// How a binary operator is laid out in LaTeX. Most are a simple infix token
/// (`{l} <token> {r}`); exponentiation stacks the right operand as a
/// superscript and division uses `\frac`, neither of which has a single
/// operator glyph.
enum BinaryOpLatex {
    Infix(&'static str),
    Superscript,
    Fraction,
}

/// LaTeX rendering for a binary operator. The tokens are chosen to be valid in
/// math mode and idiomatic: `mod` -> `\bmod` (`%` is the TeX comment
/// character, so the previous rendering silently ate the right operand),
/// `and`/`or` -> `\land`/`\lor` (`&` is an alignment tab outside an array
/// environment; `||` renders as bare bars), and the comparisons use the
/// proper relation symbols (`\neq`, `\geq`, `\leq`).
fn binary_op_latex(op: BinaryOp) -> BinaryOpLatex {
    use BinaryOpLatex::{Fraction, Infix, Superscript};
    match op {
        BinaryOp::Add => Infix("+"),
        BinaryOp::Sub => Infix("-"),
        BinaryOp::Mul => Infix("\\cdot"),
        BinaryOp::Exp => Superscript,
        BinaryOp::Div => Fraction,
        BinaryOp::Mod => Infix("\\bmod"),
        BinaryOp::Gt => Infix(">"),
        BinaryOp::Lt => Infix("<"),
        BinaryOp::Gte => Infix("\\geq"),
        BinaryOp::Lte => Infix("\\leq"),
        BinaryOp::Eq => Infix("="),
        BinaryOp::Neq => Infix("\\neq"),
        BinaryOp::And => Infix("\\land"),
        BinaryOp::Or => Infix("\\lor"),
    }
}

/// Wrap `inner` in a KaTeX `\htmlData{<attr>=START_END}` annotation. KaTeX
/// renders this as a span carrying `data-<attr>="START_END"`, giving the
/// half-open byte range `[START, END)` of the source equation text that the
/// span covers. `attr` is `eqnloc` for a syntax node (identifier, call,
/// sub-expression …) or `oploc` for the gap around an operator token -- the
/// distinction tells the equation-preview click handler whether the range may
/// have grouping parentheses at its edges to trim past. See
/// [`HtmlDataAttr`].
enum HtmlDataAttr {
    /// `data-eqnloc`: the byte range of a syntax node.
    Node,
    /// `data-oploc`: the byte range *between two operands*, holding an operator
    /// token plus any surrounding whitespace and grouping parentheses.
    Op,
}

fn latex_html_data(attr: HtmlDataAttr, start: u16, end: u16, inner: &str) -> String {
    let name = match attr {
        HtmlDataAttr::Node => "eqnloc",
        HtmlDataAttr::Op => "oploc",
    };
    format!("\\htmlData{{{name}={start}_{end}}}{{{inner}}}")
}

fn constant(text: &str, literal: &Literal) -> String {
    if literal.value().is_nan() {
        "\\mathrm{{NaN}}".to_owned()
    } else {
        text.to_owned()
    }
}

/// An identifier in math mode. `_` is TeX's subscript operator, so it has to be
/// escaped or the rest of the name renders as a subscript.
fn name(id: &str) -> String {
    let id = canonicalize(id).replace('_', "\\_");
    format!("\\mathrm{{{id}}}")
}

/// Renders a node.
///
/// When `annotate` is set, every node is wrapped in a `\htmlData{eqnloc=START_END}`
/// annotation giving the byte range it covers in the source equation, and each
/// infix binary/prefix unary operator additionally gets an annotation spanning the
/// gap between its operands -- the operator token plus any surrounding whitespace;
/// the consumer trims that range to the operator itself. Exponentiation
/// (superscript), division (`\frac`) and the postfix transpose have no operator
/// token sitting between (or before) their operands, so they get only the
/// whole-node wrapper.
fn render(expr: &Expr0, annotate: bool) -> String {
    let loc = expr.get_loc();
    let walk = |e: &Expr0| render(e, annotate);
    // A postfix `^T` binds to the one token it follows, so what it is of is grouped by
    // the rule that every operand is.
    let operand =
        |e: &Expr0, is_right: bool| paren_if_necessary(expr.shape(), e.shape(), is_right, walk(e));
    let operator = |start: u16, end: u16, token: &str| match annotate {
        true => latex_html_data(HtmlDataAttr::Op, start, end, token),
        false => token.to_string(),
    };
    let inner = match expr {
        Expr0::Const(text, literal, _) => constant(text, literal),
        Expr0::Var(id, _) => name(id.as_str()),
        Expr0::App(UntypedBuiltinFn(function, args), _) => {
            let args: Vec<String> = args.iter().map(walk).collect();
            format!("\\operatorname{{{function}}}({})", args.join(", "))
        }
        Expr0::Subscript(id, indices, _) => {
            let index = |index: &IndexExpr0| match index {
                IndexExpr0::Wildcard(_) => "*".to_string(),
                IndexExpr0::StarRange(id, _) => format!("*:{}", canonicalize(id.as_str())),
                IndexExpr0::Range(l, r, _) => format!("{}:{}", walk(l), walk(r)),
                IndexExpr0::DimPosition(n, _) => format!("@{n}"),
                IndexExpr0::Expr(e) => walk(e),
            };
            let indices: Vec<String> = indices.iter().map(index).collect();
            format!("{}[{}]", canonicalize(id.as_str()), indices.join(", "))
        }
        Expr0::Op1(UnaryOp::Transpose, of, _) => format!("{}^T", operand(of, false)),
        Expr0::Op1(op, of, _) => {
            let token = match op {
                UnaryOp::Positive => "+",
                UnaryOp::Negative => "-",
                UnaryOp::Not => "\\neg ",
                UnaryOp::Transpose => unreachable!("it is written after what it is of"),
            };
            // The operator is somewhere before its operand.
            let token = operator(loc.start, of.get_loc().start, token);
            format!("{token}{}", operand(of, false))
        }
        Expr0::Op2(op, l, r, _) => {
            let (left, right) = (operand(l, false), operand(r, true));
            match binary_op_latex(*op) {
                BinaryOpLatex::Superscript => format!("{left}^{{{right}}}"),
                BinaryOpLatex::Fraction => format!("\\frac{{{left}}}{{{right}}}"),
                BinaryOpLatex::Infix(token) => {
                    // It is somewhere between the two.
                    let token = operator(l.get_loc().end, r.get_loc().start, token);
                    format!("{left} {token} {right}")
                }
            }
        }
        Expr0::If(cond, t, f, _) => {
            let (cond, t, f) = (walk(cond), walk(t), walk(f));
            format!(
                "\\begin{{cases}}
                     {t} & \\text{{if }} {cond} \\\\
                     {f} & \\text{{else}}
                 \\end{{cases}}"
            )
        }
    };
    if annotate {
        latex_html_data(HtmlDataAttr::Node, loc.start, loc.end, &inner)
    } else {
        inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_equation_is_grouped_as_it_is_written() {
        for text in ["", "a +", "10, 20, 30"] {
            assert_eq!(equation_to_latex(text, false), None, "{text:?}");
        }
        for (text, latex) in [
            ("a + b", "\\mathrm{a} + \\mathrm{b}"),
            ("a - b", "\\mathrm{a} - \\mathrm{b}"),
            ("a_c * b", "\\mathrm{a\\_c} \\cdot \\mathrm{b}"),
            // `%` begins a comment in TeX, and `&` is an alignment tab.
            ("a mod b", "\\mathrm{a} \\bmod \\mathrm{b}"),
            ("a and b", "\\mathrm{a} \\land \\mathrm{b}"),
            ("a or b", "\\mathrm{a} \\lor \\mathrm{b}"),
            ("a ^ b", "\\mathrm{a}^{\\mathrm{b}}"),
            ("a / b", "\\frac{\\mathrm{a}}{\\mathrm{b}}"),
            ("a > b", "\\mathrm{a} > \\mathrm{b}"),
            ("a < b", "\\mathrm{a} < \\mathrm{b}"),
            ("a >= b", "\\mathrm{a} \\geq \\mathrm{b}"),
            ("a <= b", "\\mathrm{a} \\leq \\mathrm{b}"),
            ("a = b", "\\mathrm{a} = \\mathrm{b}"),
            ("a <> b", "\\mathrm{a} \\neq \\mathrm{b}"),
            ("-a", "-\\mathrm{a}"),
            ("+a", "+\\mathrm{a}"),
            ("not a", "\\neg \\mathrm{a}"),
            ("4.7", "4.7"),
            ("NAN", "\\mathrm{{NaN}}"),
            ("LOOKUP(a, 1.0)", "\\operatorname{lookup}(\\mathrm{a}, 1.0)"),
            ("a[*, *:D, 1:2, @1, b]", "a[*, *:d, 1:2, @1, \\mathrm{b}]"),
            (
                "(a + b) * c",
                "(\\mathrm{a} + \\mathrm{b}) \\cdot \\mathrm{c}",
            ),
            ("c * (a - 1)", "\\mathrm{c} \\cdot (\\mathrm{a} - 1)"),
            ("-(a + b)", "-(\\mathrm{a} + \\mathrm{b})"),
            ("a - (b - c)", "\\mathrm{a} - (\\mathrm{b} - \\mathrm{c})"),
            // `a + b^T` and `-a^T` would say that something else is transposed.
            ("a'", "\\mathrm{a}^T"),
            ("(a + b)'", "(\\mathrm{a} + \\mathrm{b})^T"),
            ("(-a)'", "(-\\mathrm{a})^T"),
        ] {
            assert_eq!(equation_to_latex(text, false).unwrap(), latex, "{text}");
        }
        let cases = equation_to_latex("b + (IF a THEN 1 ELSE 0)", false).unwrap();
        assert!(
            cases.starts_with("\\mathrm{b} + (\\begin{cases}"),
            "{cases}"
        );
        assert!(cases.ends_with("\\end{cases})"), "{cases}");
    }

    #[test]
    fn each_part_says_where_in_the_text_it_is() {
        let render = |eqn: &str| equation_to_latex(eqn, true).unwrap();

        // `incidents * avg` -- identifiers get `eqnloc`; the `*` operator gap " * "
        // (`[9,12)`) gets `oploc`, which the consumer trims to the `\cdot` itself.
        assert_eq!(
            "\\htmlData{eqnloc=0_15}{\\htmlData{eqnloc=0_9}{\\mathrm{incidents}} \\htmlData{oploc=9_12}{\\cdot} \\htmlData{eqnloc=12_15}{\\mathrm{avg}}}",
            render("incidents * avg")
        );

        // `not running` -- the `\neg` glyph's `oploc` spans `[0,4)` ("not "); the
        // consumer trims that to "not" for caret placement.
        assert_eq!(
            "\\htmlData{eqnloc=0_11}{\\htmlData{oploc=0_4}{\\neg }\\htmlData{eqnloc=4_11}{\\mathrm{running}}}",
            render("not running")
        );

        // identifier underscores are escaped as `\_` inside `\mathrm`; the `+`
        // operator gap " + " (`[3,6)`) gets `oploc`.
        assert_eq!(
            "\\htmlData{eqnloc=0_7}{\\htmlData{eqnloc=0_3}{\\mathrm{a\\_b}} \\htmlData{oploc=3_6}{+} \\htmlData{eqnloc=6_7}{\\mathrm{c}}}",
            render("a_b + c")
        );

        // What is transposed is grouped here too, and has no operator before it.
        assert_eq!(
            "\\htmlData{eqnloc=0_8}{(\\htmlData{eqnloc=1_6}{\\htmlData{eqnloc=1_2}{\\mathrm{a}} \\htmlData{oploc=2_5}{+} \\htmlData{eqnloc=5_6}{\\mathrm{b}}})^T}",
            render("(a + b)'")
        );

        // function call -- each argument is itself annotated; the call's range
        // (`eqnloc`, not `oploc`) includes the closing paren, which must not be
        // trimmed.
        assert_eq!(
            "\\htmlData{eqnloc=0_9}{\\operatorname{min}(\\htmlData{eqnloc=4_5}{\\mathrm{a}}, \\htmlData{eqnloc=7_8}{\\mathrm{b}})}",
            render("min(a, b)")
        );

        // a fixed operator (`mod` -> `\bmod`); its `oploc` spans the gap " mod "
        assert_eq!(
            "\\htmlData{eqnloc=0_7}{\\htmlData{eqnloc=0_1}{\\mathrm{a}} \\htmlData{oploc=1_6}{\\bmod} \\htmlData{eqnloc=6_7}{\\mathrm{b}}}",
            render("a mod b")
        );

        // precedence parentheses are added outside the inner node's annotation;
        // the outer `*`'s `oploc` (`[6,10)` = ") * ") will be trimmed past the `)`.
        assert_eq!(
            "\\htmlData{eqnloc=1_11}{(\\htmlData{eqnloc=1_6}{\\htmlData{eqnloc=1_2}{\\mathrm{a}} \\htmlData{oploc=2_5}{+} \\htmlData{eqnloc=5_6}{\\mathrm{b}}}) \\htmlData{oploc=6_10}{\\cdot} \\htmlData{eqnloc=10_11}{\\mathrm{c}}}",
            render("(a + b) * c")
        );
    }
}
