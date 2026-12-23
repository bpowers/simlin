// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Equation text to a tree, in one pass over the bytes. There is no other reader of
//! equations: what one means to a run and what a file or an edit makes of it start
//! from the same tree.
//!
//! What differs is how the names in it are kept ([`Keep`]). simlin-compiler parses
//! every equation of a project into one [`Ast`] of [`Sym`]s, which are quick to
//! compare; [`Expr0`](crate::ast::Expr0), for what writes equations back, is made
//! from one of the names as a person wrote them.

use std::fmt::Debug;

use unicode_xid::UnicodeXID;

use crate::ast::BinaryOp;
use crate::function::Function;
use crate::names::{Names, Sym};

/// How a parser keeps the names of a text.
pub trait Keep<'a> {
    type Name: Copy + PartialEq + Debug;
    /// A name as it is written, in its quotes if it has them.
    fn name(&mut self, written: &'a str) -> Self::Name;
    fn function(&mut self, f: Function) -> Self::Name;
    /// Whether a name without quotes is that of a function which is written without
    /// parentheses ([`Function::is_bare`]).
    fn is_bare(&self, name: Self::Name) -> bool;
}

impl Keep<'_> for Names {
    type Name = Sym;
    fn name(&mut self, written: &str) -> Sym {
        self.sym(written)
    }
    fn function(&mut self, f: Function) -> Sym {
        f.sym()
    }
    fn is_bare(&self, name: Sym) -> bool {
        Function::from_sym(name).is_some_and(Function::is_bare)
    }
}

/// Keeps each name as it is written, and a function whose name is of several words
/// by its canonical one.
pub struct AsWritten;

impl<'a> Keep<'a> for AsWritten {
    type Name = &'a str;
    fn name(&mut self, written: &'a str) -> &'a str {
        written
    }
    fn function(&mut self, f: Function) -> &'a str {
        f.name()
    }
    fn is_bare(&self, name: &'a str) -> bool {
        Function::named(name).is_some_and(Function::is_bare)
    }
}

/// A node of an [`Ast`].
pub type NodeId = u32;

/// A run of node ids in an [`Ast`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct List {
    at: u32,
    len: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Node<N = Sym> {
    Number(f64),
    Name(N),
    Call(N, List),
    /// A variable at some subscripts.
    Index(N, List),
    Negate(NodeId),
    Plus(NodeId),
    Not(NodeId),
    Transpose(NodeId),
    Binary(BinaryOp, NodeId, NodeId),
    If(NodeId, NodeId, NodeId),
    /// `*` in a subscript.
    Star,
    /// `*:Sub` in a subscript.
    StarOf(N),
    /// `a:b` in a subscript.
    Range(NodeId, NodeId),
    /// `@n` in a subscript.
    Position(u32),
    /// What a conveyor starts with, where that is said for each unit of time.
    /// Nothing else is one ([`parse_start`]), and it is in no other node.
    List(List),
}

/// A range of bytes in an equation's text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// Equations as trees. A node comes after those that it is over.
pub struct Ast<N = Sym> {
    nodes: Vec<Node<N>>,
    spans: Vec<Span>,
    /// How many nodes deep each one is. The terms of a sum are side by side
    /// ([`Ast::terms`]), however many there are.
    depths: Vec<u32>,
    lists: Vec<NodeId>,
}

/// Why a text is not an equation, and where in it.
#[derive(Clone, PartialEq, Debug)]
pub struct ParseError {
    pub span: Span,
    pub message: &'static str,
    /// Whether all there is may be the start of an equation.
    pub is_unfinished: bool,
}

impl<N> Default for Ast<N> {
    fn default() -> Self {
        Ast {
            nodes: Vec::new(),
            spans: Vec::new(),
            depths: Vec::new(),
            lists: Vec::new(),
        }
    }
}

impl<N: Copy> Ast<N> {
    /// Every node, in order.
    pub fn ids(&self) -> std::ops::Range<NodeId> {
        0..self.nodes.len() as NodeId
    }

    pub fn node(&self, n: NodeId) -> Node<N> {
        self.nodes[n as usize]
    }

    /// Where in its equation's text a node is.
    pub fn span(&self, n: NodeId) -> Span {
        self.spans[n as usize]
    }

    pub fn list(&self, l: List) -> &[NodeId] {
        &self.lists[l.at as usize..(l.at + l.len) as usize]
    }

    /// The operands of a chain of operators, from the first on. In the tree each
    /// has those before it on its left, and a chain can be of any length, so
    /// whoever goes through a tree goes through these one after another.
    pub fn terms(&self, mut n: NodeId) -> Vec<NodeId> {
        let mut terms = Vec::new();
        while let Node::Binary(_, before, last) = self.node(n) {
            terms.push(last);
            n = before;
        }
        terms.push(n);
        terms.reverse();
        terms
    }

    /// Whether it is `0+0`, which XMILE files that came from Vensim have for
    /// the equation of a table that has none.
    pub fn is_zero_plus_zero(&self, n: NodeId) -> bool {
        let zero = |n: NodeId| matches!(self.node(n), Node::Number(0.0));
        matches!(self.node(n), Node::Binary(BinaryOp::Add, a, b) if zero(a) && zero(b))
    }

    fn push(&mut self, n: Node<N>, start: u32, end: u32) -> NodeId {
        let of = |n: NodeId| self.depths[n as usize];
        let below = match n {
            Node::Binary(_, a, b) => (of(a) - 1).max(of(b)),
            Node::Number(_) | Node::Name(_) | Node::Star | Node::StarOf(_) | Node::Position(_) => 0,
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) | Node::Transpose(a) => of(a),
            Node::Range(a, b) => of(a).max(of(b)),
            Node::If(a, b, c) => of(a).max(of(b)).max(of(c)),
            Node::Call(_, l) | Node::Index(_, l) | Node::List(l) => {
                self.list(l).iter().map(|&n| of(n)).max().unwrap_or(0)
            }
        };
        self.depths.push(below + 1);
        self.nodes.push(n);
        self.spans.push(Span { start, end });
        self.nodes.len() as NodeId - 1
    }

    fn push_list(&mut self, items: impl IntoIterator<Item = NodeId>) -> List {
        let at = self.lists.len() as u32;
        self.lists.extend(items);
        List {
            at,
            len: self.lists.len() as u32 - at,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Token<N> {
    Number(f64),
    Name {
        name: N,
        quoted: bool,
    },
    If,
    Then,
    Else,
    Not,
    Operator(BinaryOp),
    /// `//`, which gives 0 for a division by 0.
    SafeDivide,
    Open,
    Close,
    OpenSubscript,
    CloseSubscript,
    Comma,
    Colon,
    Transpose,
    At,
    End,
}

/// The tokens of a text, each with where it is. As an iterator it goes on past what
/// has no meaning.
pub struct Tokens<'a, 'k, K> {
    text: &'a str,
    keep: &'k mut K,
    /// Where the token it is at starts and ends.
    start: u32,
    end: u32,
}

struct Parser<'a, 'k, K: Keep<'a>> {
    tokens: Tokens<'a, 'k, K>,
    ast: &'k mut Ast<K::Name>,
    /// What the lists being read have so far, the innermost's last.
    pending: Vec<NodeId>,
    token: Token<K::Name>,
    /// Where the token before this one started and ended.
    last_start: u32,
    last_end: u32,
    /// How many expressions the one being read is inside.
    depth: u32,
}

/// The deepest an expression may be: this and every later pass follow the nesting
/// on the stack.
///
/// What there is for it is the stack of a worker in a browser, which nobody here
/// can set. Chrome's has 500 KB, by how deep JavaScript goes there (version 149);
/// Safari's could not be measured. In the module that ships the deepest of each
/// form takes less than 250 KB of it in V8, for all that is done with an equation
/// (`src/engine/tests/deep-equations.test.ts`).
pub const DEEPEST: u32 = 200;

/// Runs a test on a stack of 1 MB, the least that a program starts with anywhere,
/// where all that is as deep as [`DEEPEST`] has to go. What a debug build's frames
/// take is many times what an optimized one's do.
#[cfg(any(test, feature = "test-support"))]
pub fn on_a_small_stack(test: fn()) {
    let size = if cfg!(debug_assertions) {
        8 << 20
    } else {
        1 << 20
    };
    let thread = std::thread::Builder::new().stack_size(size).spawn(test);
    thread.expect("a thread").join().expect("it has the room");
}

/// How tightly a sign or `not` binds: looser than `^` and tighter than all else, so
/// that only `^` is a part of what it is of.
const PREFIX: u8 = BinaryOp::Exp.precedence();

const TOO_DEEP: &str = "this is nested too deeply";
const MORE: &str = "there is more here than one expression";
const UNCLOSED_NAME: &str = "this quoted name is never closed";

pub type Parsed<T> = Result<T, ParseError>;

/// Parses one equation; `None` for one with nothing in it but space and
/// comments.
pub fn parse<'a, K: Keep<'a>>(
    text: &'a str,
    keep: &mut K,
    ast: &mut Ast<K::Name>,
) -> Parsed<Option<NodeId>> {
    parse_as(text, keep, ast, false)
}

/// Parses what a conveyor starts with: an equation, or a [`Node::List`] of
/// several with commas between, and one after the last if a person wrote it.
pub fn parse_start<'a, K: Keep<'a>>(
    text: &'a str,
    keep: &mut K,
    ast: &mut Ast<K::Name>,
) -> Parsed<Option<NodeId>> {
    parse_as(text, keep, ast, true)
}

fn parse_as<'a, K: Keep<'a>>(
    text: &'a str,
    keep: &mut K,
    ast: &mut Ast<K::Name>,
    can_be_list: bool,
) -> Parsed<Option<NodeId>> {
    let mut p = Parser {
        tokens: Tokens::new(text, keep),
        ast,
        pending: Vec::new(),
        token: Token::End,
        last_start: 0,
        last_end: 0,
        depth: 0,
    };
    p.next()?;
    if p.token == Token::End {
        return Ok(None);
    }
    let mut n = p.expression(0)?;
    if can_be_list && p.token == Token::Comma {
        let start = p.ast.span(n).start;
        let mut items = vec![n];
        while p.token == Token::Comma {
            p.next()?;
            if p.token != Token::End {
                items.push(p.expression(0)?);
            }
        }
        let items = p.ast.push_list(items);
        n = p.ast.push(Node::List(items), start, p.last_end);
    }
    if p.token != Token::End {
        return p.error(MORE);
    }
    if p.ast.depths[n as usize] > DEEPEST {
        return error_at(p.ast.span(n), TOO_DEEP);
    }
    Ok(Some(n))
}

/// The names in a text that is no equation, those of functions aside, each with
/// whether it is in a subscript: what there is to be had of an equation that is
/// being typed.
pub fn names_in(text: &str, names: &mut Names) -> Vec<(Sym, bool)> {
    let mut subscripts = 0u32;
    let name = |(token, _)| {
        match token {
            Token::OpenSubscript => subscripts += 1,
            Token::CloseSubscript => subscripts = subscripts.saturating_sub(1),
            Token::Name { name, quoted } if quoted || Function::from_sym(name).is_none() => {
                return Some((name, subscripts > 0));
            }
            _ => {}
        }
        None
    };
    Tokens::new(text, names)
        .flatten()
        .filter_map(name)
        .collect()
}

/// The length of the word `s` starts with: a name without quotes, with periods
/// in it, or a keyword.
fn word_length(s: &str) -> usize {
    let starts = |c: char| c == '_' || UnicodeXID::is_xid_start(c);
    let is_in = |c: char| c == '_' || c == '.' || UnicodeXID::is_xid_continue(c);
    if s.starts_with(starts) {
        s.find(|c| !is_in(c)).unwrap_or(s.len())
    } else {
        0
    }
}

/// Whether an equation can have all of a text as one word.
pub fn is_word(text: &str) -> bool {
    !text.is_empty() && word_length(text) == text.len()
}

/// The keyword that a word is, in letters of either case.
fn keyword<N>(word: &str) -> Option<Token<N>> {
    let is = |keyword: &str| word.eq_ignore_ascii_case(keyword);
    // By length and first letter, so that few words are compared with more
    // than one keyword.
    Some(match (word.len(), word.as_bytes().first()? | 0x20) {
        (2, b'i') if is("if") => Token::If,
        (4, b't') if is("then") => Token::Then,
        (4, b'e') if is("else") => Token::Else,
        (3, b'n') if is("not") => Token::Not,
        (3, b'n') if is("nan") => Token::Number(f64::NAN),
        (3, b'm') if is("mod") => Token::Operator(BinaryOp::Mod),
        (3, b'a') if is("and") => Token::Operator(BinaryOp::And),
        (2, b'o') if is("or") => Token::Operator(BinaryOp::Or),
        _ => return None,
    })
}

/// Whether a word is a keyword, so that no name can be written so without quotes.
pub fn is_keyword(word: &str) -> bool {
    keyword::<Sym>(word).is_some()
}

/// The length of the number `s` starts with. It may be of what is no number, as
/// `1e` is, which reading it then says.
pub fn number_length(s: &[u8]) -> usize {
    let digits = |from: usize| {
        from + s[from.min(s.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut i = digits(0);
    if s.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let signed = matches!(s.get(i + 1), Some(b'-' | b'+'));
        i = digits(i + if signed { 2 } else { 1 });
    }
    i
}

fn error_at<T>(span: Span, message: &'static str) -> Parsed<T> {
    Err(ParseError {
        span,
        message,
        is_unfinished: false,
    })
}

fn span(start: usize, end: usize) -> Span {
    Span {
        start: start as u32,
        end: end as u32,
    }
}

impl<'a, 'k, K: Keep<'a>> Tokens<'a, 'k, K> {
    /// At the start of a text, before its first token.
    pub fn new(text: &'a str, keep: &'k mut K) -> Self {
        Tokens {
            text,
            keep,
            start: 0,
            end: 0,
        }
    }

    /// Where the space and comments from `i` on end.
    fn skip_space(&self, mut i: usize) -> Parsed<usize> {
        while let Some(c) = self.text[i..].chars().next() {
            if c.is_whitespace() {
                i += c.len_utf8();
            } else if c == '{' {
                match self.text[i..].find('}') {
                    Some(n) => i += n + 1,
                    None => {
                        let rest = span(i, self.text.len());
                        return error_at(rest, "this comment is never closed");
                    }
                }
            } else {
                break;
            }
        }
        Ok(i)
    }

    /// Goes on to the next token.
    fn read(&mut self) -> Parsed<Token<K::Name>> {
        let i = self.skip_space(self.end as usize)?;
        let s = &self.text.as_bytes()[i..];
        let then = s.get(1).copied();
        let op = |op: BinaryOp, len: usize| (Token::Operator(op), len);
        let (token, len) = match s.first() {
            None => (Token::End, 0),
            Some(b'(') => (Token::Open, 1),
            Some(b')') => (Token::Close, 1),
            Some(b'[') => (Token::OpenSubscript, 1),
            Some(b']') => (Token::CloseSubscript, 1),
            Some(b',') => (Token::Comma, 1),
            Some(b':') => (Token::Colon, 1),
            Some(b'\'') => (Token::Transpose, 1),
            Some(b'@') => (Token::At, 1),
            Some(b'+') => op(BinaryOp::Add, 1),
            Some(b'-') => op(BinaryOp::Sub, 1),
            Some(b'*') => op(BinaryOp::Mul, 1),
            Some(b'/') if then == Some(b'/') => (Token::SafeDivide, 2),
            Some(b'/') => op(BinaryOp::Div, 1),
            Some(b'^') => op(BinaryOp::Exp, 1),
            Some(b'=') => op(BinaryOp::Eq, 1),
            Some(b'<') if then == Some(b'>') => op(BinaryOp::Neq, 2),
            Some(b'<') if then == Some(b'=') => op(BinaryOp::Lte, 2),
            Some(b'<') => op(BinaryOp::Lt, 1),
            Some(b'>') if then == Some(b'=') => op(BinaryOp::Gte, 2),
            Some(b'>') => op(BinaryOp::Gt, 1),
            Some(b'&') if then == Some(b'&') => op(BinaryOp::And, 2),
            Some(b'|') if then == Some(b'|') => op(BinaryOp::Or, 2),
            Some(b'"') => match self.text[i + 1..].find('"') {
                Some(n) => {
                    let name = self.keep.name(&self.text[i..i + n + 2]);
                    (Token::Name { name, quoted: true }, n + 2)
                }
                None => return error_at(span(i, self.text.len()), UNCLOSED_NAME),
            },
            Some(b'0'..=b'9' | b'.') => {
                let n = number_length(s);
                match self.text[i..i + n].parse() {
                    Ok(v) => (Token::Number(v), n),
                    Err(_) => return error_at(span(i, i + n), "this is not a number"),
                }
            }
            Some(_) => self.word(i)?,
        };
        (self.start, self.end) = (i as u32, (i + len) as u32);
        Ok(token)
    }

    /// A name or a keyword at `i`, and its length.
    fn word(&mut self, i: usize) -> Parsed<(Token<K::Name>, usize)> {
        let rest = &self.text[i..];
        let len = word_length(rest);
        if len == 0 {
            let c = rest.chars().next().map_or(1, char::len_utf8);
            return error_at(span(i, i + c), "this character has no meaning here");
        }
        let word = &rest[..len];
        let token = keyword(word).unwrap_or_else(|| Token::Name {
            name: self.keep.name(word),
            quoted: false,
        });
        Ok((token, len))
    }
}

impl<'a, K: Keep<'a>> Iterator for Tokens<'a, '_, K> {
    type Item = Parsed<(Token<K::Name>, Span)>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.read() {
            Ok(Token::End) => None,
            Ok(token) => {
                let (start, end) = (self.start, self.end);
                Some(Ok((token, Span { start, end })))
            }
            // On after the character that has no meaning. What follows a brace
            // that is never closed is a comment.
            Err(e) => {
                let rest = &self.text[e.span.start as usize..];
                let c = rest.chars().next().filter(|&c| c != '{');
                let past = c.map_or(rest.len(), char::len_utf8);
                self.end = e.span.start + past as u32;
                Some(Err(e))
            }
        }
    }
}

impl<'a, K: Keep<'a>> Parser<'a, '_, K> {
    /// Goes on to the next token.
    fn next(&mut self) -> Parsed<()> {
        (self.last_start, self.last_end) = (self.tokens.start, self.tokens.end);
        self.token = self.tokens.read()?;
        Ok(())
    }

    /// The text of the token it is at.
    fn written(&self) -> &'a str {
        &self.tokens.text[self.tokens.start as usize..self.tokens.end as usize]
    }

    /// Fault with the token it is at. A text that ends where something belongs
    /// is at fault in its last token, whatever space and comments come after:
    /// past the end there is nothing to show.
    fn error<T>(&self, message: &'static str) -> Parsed<T> {
        if self.token != Token::End {
            let (start, end) = (self.tokens.start, self.tokens.end);
            return error_at(Span { start, end }, message);
        }
        Err(ParseError {
            span: Span {
                start: self.last_start,
                end: self.last_end,
            },
            message: "the equation ends unexpectedly",
            is_unfinished: true,
        })
    }

    /// Goes past a token that has to be here.
    fn expect(&mut self, token: Token<K::Name>, message: &'static str) -> Parsed<()> {
        if self.token == token {
            self.next()
        } else {
            self.error(message)
        }
    }

    /// An expression whose operators all bind at least as tightly as `least`,
    /// by precedence climbing.
    fn expression(&mut self, least: u8) -> Parsed<NodeId> {
        self.depth += 1;
        let n = if self.depth > DEEPEST {
            self.error(TOO_DEEP)
        } else {
            self.operators(least)
        };
        self.depth -= 1;
        n
    }

    /// Every operator is left associative but `^`, whose left side binds
    /// tighter than a sign and whose right side may have one (XMILE 1.0 section
    /// 3.3.1).
    fn operators(&mut self, least: u8) -> Parsed<NodeId> {
        let mut left = self.operand()?;
        loop {
            let op = match self.token {
                Token::Operator(op) => op,
                Token::SafeDivide => BinaryOp::Div,
                _ => return Ok(left),
            };
            if op.precedence() < least {
                return Ok(left);
            }
            let safe = self.token == Token::SafeDivide;
            self.next()?;
            let right = self.expression(if op == BinaryOp::Exp {
                PREFIX
            } else {
                op.precedence() + 1
            })?;
            let node = if safe {
                let name = self.tokens.keep.function(Function::SafeDiv);
                Node::Call(name, self.ast.push_list([left, right]))
            } else {
                Node::Binary(op, left, right)
            };
            left = self
                .ast
                .push(node, self.ast.span(left).start, self.last_end);
        }
    }

    fn operand(&mut self) -> Parsed<NodeId> {
        let start = self.tokens.start;
        let node = match self.token {
            Token::If => {
                self.next()?;
                let c = self.expression(0)?;
                self.expect(Token::Then, "`then` belongs here")?;
                let t = self.expression(0)?;
                self.expect(Token::Else, "`else` belongs here")?;
                Node::If(c, t, self.expression(0)?)
            }
            Token::Operator(BinaryOp::Sub) => {
                self.next()?;
                Node::Negate(self.expression(PREFIX)?)
            }
            Token::Operator(BinaryOp::Add) => {
                self.next()?;
                Node::Plus(self.expression(PREFIX)?)
            }
            Token::Not => {
                self.next()?;
                Node::Not(self.expression(PREFIX)?)
            }
            _ => return self.value(),
        };
        Ok(self.ast.push(node, start, self.last_end))
    }

    /// A number, a name, a call, an element or an expression in brackets,
    /// transposed or not.
    fn value(&mut self) -> Parsed<NodeId> {
        let start = self.tokens.start;
        let mut n = match self.token {
            Token::Number(v) => {
                self.next()?;
                self.ast.push(Node::Number(v), start, self.last_end)
            }
            Token::Open => {
                self.next()?;
                let n = self.expression(0)?;
                self.expect(Token::Close, "`)` belongs here")?;
                n
            }
            Token::Name { name, quoted } => {
                let word = self.written();
                self.next()?;
                let node = match self.spaced_function(word)? {
                    Some(name) => self.named(name, false)?,
                    None => self.named(name, quoted)?,
                };
                self.ast.push(node, start, self.last_end)
            }
            _ => return self.error("a value belongs here"),
        };
        while self.token == Token::Transpose {
            self.next()?;
            n = self.ast.push(Node::Transpose(n), start, self.last_end);
        }
        Ok(n)
    }

    fn named(&mut self, name: K::Name, quoted: bool) -> Parsed<Node<K::Name>> {
        Ok(match self.token {
            Token::Open => Node::Call(
                name,
                self.list(Token::Close, "`)` belongs here", |p| p.expression(0))?,
            ),
            Token::OpenSubscript => Node::Index(
                name,
                self.list(Token::CloseSubscript, "`]` belongs here", Self::subscript)?,
            ),
            // The clock's names and the constants are calls without
            // parentheses.
            _ if !quoted && self.tokens.keep.is_bare(name) => {
                Node::Call(name, self.ast.push_list([]))
            }
            _ => Node::Name(name),
        })
    }

    /// `VECTOR SELECT(` and its like: the functions whose names Vensim writes
    /// with spaces. `first` is the word before the token it is at.
    fn spaced_function(&mut self, first: &str) -> Parsed<Option<K::Name>> {
        let is = |word: &str| first.eq_ignore_ascii_case(word);
        let is_name = |token| matches!(token, Token::Name { quoted: false, .. });
        if !(is("vector") || is("allocate")) || !is_name(self.token) {
            return Ok(None);
        }
        let whole = self.last_start;
        let (start, end) = (self.tokens.start, self.tokens.end);
        let mut name = first.to_string();
        while is_name(self.token) {
            name.push('_');
            name.push_str(self.written());
            self.next()?;
        }
        match (Function::named(&name), self.token == Token::Open) {
            (Some(f), true) => Ok(Some(self.tokens.keep.function(f))),
            (Some(_), false) => self.error("`(` belongs here"),
            (None, true) => {
                let (start, end) = (whole, self.last_end);
                error_at(Span { start, end }, "there is no function of this name")
            }
            (None, false) => error_at(Span { start, end }, MORE),
        }
    }

    /// Items with commas between, and one after the last if a person wrote it,
    /// up to and past `close`.
    fn list(
        &mut self,
        close: Token<K::Name>,
        message: &'static str,
        item: fn(&mut Self) -> Parsed<NodeId>,
    ) -> Parsed<List> {
        self.next()?;
        let mark = self.pending.len();
        while self.token != close {
            let n = item(self)?;
            self.pending.push(n);
            if self.token != Token::Comma {
                break;
            }
            self.next()?;
        }
        self.expect(close, message)?;
        Ok(self.ast.push_list(self.pending.drain(mark..)))
    }

    fn subscript(&mut self) -> Parsed<NodeId> {
        let start = self.tokens.start;
        let node = match self.token {
            Token::Operator(BinaryOp::Mul) => {
                self.next()?;
                if self.token == Token::Colon {
                    self.next()?;
                    let Token::Name { name, .. } = self.token else {
                        return self.error("a dimension's name belongs here");
                    };
                    self.next()?;
                    Node::StarOf(name)
                } else {
                    Node::Star
                }
            }
            Token::At => {
                self.next()?;
                match self.token {
                    Token::Number(n)
                        if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n) =>
                    {
                        self.next()?;
                        Node::Position(n as u32)
                    }
                    _ => return self.error("a whole number belongs here"),
                }
            }
            // `Sub.*` is another way to write `*:Sub`. A period is a part of a
            // word, so it is at the end of this one.
            Token::Name { quoted: false, .. } if self.written().ends_with('.') => {
                let name = self.written().trim_end_matches('.');
                let sub = self.tokens.keep.name(name);
                self.next()?;
                self.expect(Token::Operator(BinaryOp::Mul), "`*` belongs here")?;
                Node::StarOf(sub)
            }
            _ => {
                let from = self.expression(0)?;
                if self.token != Token::Colon {
                    return Ok(from);
                }
                self.next()?;
                Node::Range(from, self.expression(0)?)
            }
        };
        Ok(self.ast.push(node, start, self.last_end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree with every operation in brackets, or what is wrong and where.
    fn show(text: &str) -> String {
        fn go(a: &Ast, names: &Names, n: NodeId) -> String {
            let go = |n: NodeId| go(a, names, n);
            let list = |l: List| {
                a.list(l)
                    .iter()
                    .map(|&n| go(n))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            match a.node(n) {
                Node::Number(v) => format!("{v}"),
                Node::Name(s) => names.str(s).into(),
                Node::Call(s, l) => format!("{}({})", names.str(s), list(l)),
                Node::Index(s, l) => format!("{}[{}]", names.str(s), list(l)),
                Node::Negate(n) => format!("-({})", go(n)),
                Node::Plus(n) => format!("+({})", go(n)),
                Node::Not(n) => format!("!({})", go(n)),
                Node::Transpose(n) => format!("({})'", go(n)),
                Node::Binary(op, l, r) => format!("({} {op:?} {})", go(l), go(r)),
                Node::If(c, t, f) => format!("if({};{};{})", go(c), go(t), go(f)),
                Node::Star => "*".into(),
                Node::StarOf(s) => format!("*:{}", names.str(s)),
                Node::Range(f, t) => format!("{}:{}", go(f), go(t)),
                Node::Position(p) => format!("@{p}"),
                Node::List(l) => list(l),
            }
        }
        let (mut a, mut names) = (Ast::default(), Names::default());
        match parse(text, &mut names, &mut a) {
            Ok(Some(n)) => go(&a, &names, n),
            Ok(None) => "nothing".into(),
            Err(e) => format!("{}..{}: {}", e.span.start, e.span.end, e.message),
        }
    }

    #[track_caller]
    fn check(rows: &[(&str, &str)]) {
        rows.iter()
            .for_each(|(text, want)| assert_eq!(show(text), *want, "{text}"));
    }

    #[test]
    fn precedence() {
        check(&[
            ("1+2*3", "(1 Add (2 Mul 3))"),
            ("1-2-3", "((1 Sub 2) Sub 3)"),
            ("2^3^2", "(2 Exp (3 Exp 2))"),
            ("-2^2", "-((2 Exp 2))"),
            ("+2 / 4", "(+(2) Div 4)"),
            ("2^-1*3", "((2 Exp -(1)) Mul 3)"),
            ("-a*b", "(-(a) Mul b)"),
            ("a < b = c >= d", "((a Lt b) Eq (c Gte d))"),
            ("a <= b <> c > d", "((a Lte b) Neq (c Gt d))"),
            ("not a and b or c", "((!(a) And b) Or c)"),
            ("a OR b AND c", "(a Or (b And c))"),
            ("a && b || c", "((a And b) Or c)"),
            ("a // b / c", "(safediv(a,b) Div c)"),
            ("if a then b else c + 1", "if(a;b;(c Add 1))"),
            ("5 mod 3 {why} * 2", "((5 Mod 3) Mul 2)"),
        ]);
    }

    #[test]
    fn names_calls_and_subscripts() {
        check(&[
            ("SMTH1(x, 5,)", "smth1(x,5)"),
            ("Time", "time()"),
            ("\"Time\"", "time"),
            ("x[*, *:Sub, @2, a, 1:3]", "x[*,*:sub,@2,a,1:3]"),
            ("x[Sub.*]", "x[*:sub]"),
            ("x[Sub.a]", "x[sub\u{b7}a]"),
            ("m[a,b]'", "(m[a,b])'"),
            ("a''", "((a)')'"),
            ("f(a)' * b", "((f(a))' Mul b)"),
            ("x[a, b,]", "x[a,b]"),
            ("x[]", "x[]"),
            ("f()", "f()"),
            ("Vector Sort Order(x[*], 1)", "vector_sort_order(x[*],1)"),
            ("vector + 1", "(vector Add 1)"),
            ("1.5e-3 + .5 + 2E2", "((0.0015 Add 0.5) Add 200)"),
            ("nan", "NaN"),
            ("\u{e9}t\u{e9}.x", "\u{e9}t\u{e9}\u{b7}x"),
            (" {empty} ", "nothing"),
            ("\u{a0}\u{2003}a\u{a0}+\u{a0}b", "(a Add b)"),
        ]);
    }

    /// Where a word stands alone it is a name, or it is none in letters of any case.
    #[test]
    fn a_keyword_is_no_name() {
        for word in ["if", "then", "else", "not", "nan", "mod", "and", "or"] {
            for word in [word.to_string(), word.to_uppercase()] {
                assert!(is_keyword(&word), "{word}");
                let mut names = AsWritten;
                let token = Tokens::new(&word, &mut names).next().unwrap().unwrap().0;
                assert!(!matches!(token, Token::Name { .. }), "{word}");
                let quoted = format!("\"{word}\"");
                assert_eq!(show(&quoted), word.to_lowercase());
            }
        }
        for word in ["", "i", "ifs", "nano", "dt", "sum", "an\u{212a}"] {
            assert!(!is_keyword(word), "{word}");
        }
    }

    /// Whoever asks for the tokens alone gets those on both sides of what is none.
    #[test]
    fn tokens_go_on_past_what_has_no_meaning() {
        for (text, want) in [
            ("a $ b", &["a", "wrong", "b"][..]),
            ("\u{20ac}\u{20ac}+x", &["wrong", "wrong", "+", "x"]),
            ("a \"b + c", &["a", "wrong", "b", "+", "c"]),
            ("a {b} c {d", &["a", "c", "wrong"]),
        ] {
            let mut names = AsWritten;
            let tokens = Tokens::new(text, &mut names).map(|token| match token {
                Ok((_, at)) => &text[at.start as usize..at.end as usize],
                Err(_) => "wrong",
            });
            assert_eq!(tokens.collect::<Vec<_>>(), want, "{text}");
        }
    }

    #[test]
    fn errors_point_at_the_text() {
        check(&[
            ("1 +", "2..3: the equation ends unexpectedly"),
            ("1 + ", "2..3: the equation ends unexpectedly"),
            ("1 +\n\n", "2..3: the equation ends unexpectedly"),
            ("1 + {more to come}", "2..3: the equation ends unexpectedly"),
            (
                "max(\u{e9}t\u{e9}, ",
                "9..10: the equation ends unexpectedly",
            ),
            ("a b", "2..3: there is more here than one expression"),
            ("(a", "1..2: the equation ends unexpectedly"),
            ("(a]", "2..3: `)` belongs here"),
            ("f(a]", "3..4: `)` belongs here"),
            ("x[a)", "3..4: `]` belongs here"),
            ("if a b", "5..6: `then` belongs here"),
            ("if a then b c", "12..13: `else` belongs here"),
            ("a $ b", "2..3: this character has no meaning here"),
            ("a + \u{20ac}", "4..7: this character has no meaning here"),
            ("1e + 2", "0..2: this is not a number"),
            ("1 + {why", "4..8: this comment is never closed"),
            ("1 + \"why", "4..8: this quoted name is never closed"),
            ("x[*:3]", "4..5: a dimension's name belongs here"),
            ("x[@1.5]", "3..6: a whole number belongs here"),
            ("x[Sub. + 1]", "7..8: `*` belongs here"),
            // The functions whose names have spaces.
            (
                "1 + VECTOR SELCT(x)",
                "4..16: there is no function of this name",
            ),
            (
                "allocate up(x, y)",
                "0..11: there is no function of this name",
            ),
            ("vector select + 1", "14..15: `(` belongs here"),
            ("vector a b", "7..8: there is more here than one expression"),
            // What is subscripted is a name.
            ("(a)[1]", "3..4: there is more here than one expression"),
            ("f(a)[1]", "4..5: there is more here than one expression"),
        ]);
    }

    /// One that is too deep is refused before it is followed any further: these
    /// would overflow any stack.
    #[test]
    fn what_is_too_deep_is_said() {
        let ends = |text: String, what: &str| {
            let (mut a, mut names) = (Ast::default(), Names::default());
            let wrong = parse(&text, &mut names, &mut a).expect_err("it is too deep");
            assert!(wrong.message.ends_with(what), "{}", wrong.message);
        };
        for open in [
            "(",
            "-",
            "not ",
            "abs(",
            "x[",
            "2^",
            "if 1 then 2 else ",
            "if (",
        ] {
            ends(open.repeat(200_000), "nested too deeply");
        }
        let deep = format!("a{}", "'".repeat(200_000));
        for text in [
            format!("if {deep} then 1 else 2"),
            format!("if 1 then {deep} else 2"),
            format!("if 1 then 2 else {deep}"),
        ] {
            ends(text, "nested too deeply");
        }
        ends("1+".repeat(200_000), "ends unexpectedly");
        ends(format!("a{}", "'".repeat(200_000)), "nested too deeply");
        ends(format!("{}1", "1//".repeat(200_000)), "nested too deeply");
        check(&[("not ((not a))", "!(!(a))")]);
        assert!(show(&format!("a{}+ 1", "\u{a0}".repeat(200_000))) == "(a Add 1)");
    }

    /// A long sum has no depth: its terms are gone through one after another.
    #[test]
    fn a_chain_is_not_deep() {
        let (mut a, mut names) = (Ast::default(), Names::default());
        let text = format!("0{}", " + 1 - 2".repeat(100_000));
        let n = parse(&text, &mut names, &mut a)
            .expect("it is a sum")
            .expect("it is there");
        assert_eq!((a.depths[n as usize], a.terms(n).len()), (2, 200_001));
        // What is in a term, or before it in brackets, is.
        for (text, depth) in [
            ("a + b", 2),
            ("a + (b + c)", 3),
            ("(a + -b) + c", 3),
            ("f(a + b)", 3),
        ] {
            let n = parse(text, &mut names, &mut a).expect(text).expect(text);
            assert_eq!(a.depths[n as usize], depth, "{text}");
        }
    }
}
