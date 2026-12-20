// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::hash::{Hash, Hasher};

/// The value of a number in an equation, which is the same as another where its bits
/// are. So an equation with a NaN in it equals itself, and equal ones hash alike.
///
/// The two zeros are two by their bits. No text has the second: the lexer reads no
/// sign, and `-0` is a negation.
#[derive(Copy, Clone)]
pub struct Literal(f64);

impl Literal {
    pub const fn new(value: f64) -> Self {
        Literal(value)
    }

    pub const fn value(self) -> f64 {
        self.0
    }
}

impl std::fmt::Debug for Literal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

impl PartialEq for Literal {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Literal {}

impl Hash for Literal {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

#[cfg(test)]
mod tests {
    use crate::ast::{Expr0, UnaryOp};

    #[test]
    fn an_equation_with_a_nan_equals_itself() {
        let parse = |text: &str| Expr0::new(text).unwrap().unwrap();
        assert_eq!(parse("1 + nan"), parse("1 + nan"));
        assert_ne!(parse("1 + nan"), parse("2 + nan"));
        let Expr0::Op1(UnaryOp::Negative, zero, _) = parse("-0") else {
            panic!("it is a negation");
        };
        assert!(matches!(*zero, Expr0::Const(_, n, _) if n.value().is_sign_positive()));
    }
}
