// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The builtin functions: their names, and how each takes its arguments.
//!
//! What a call of one comes to is simlin-compiler's to say. Functions that keep state
//! of their own, as a smooth does, are models and not builtins (`lower::library` there).

use crate::names::Sym;

macro_rules! functions {
    ($($variant:ident $name:literal $fewest:literal $most:literal;)*) => {
        /// A builtin function.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Function { $($variant),* }

        impl Function {
            /// Every one, in the order [`crate::names::Names`] gives their
            /// names symbols.
            pub const ALL: &'static [Function] = &[$(Function::$variant),*];

            /// Its canonical name.
            pub fn name(self) -> &'static str {
                match self { $(Function::$variant => $name),* }
            }

            /// The fewest and the most arguments a call may have.
            pub fn arity(self) -> (usize, usize) {
                match self { $(Function::$variant => ($fewest, $most)),* }
            }
        }
    };
}

functions! {
    // Of one value, element by element.
    Abs "abs" 1 1;
    Arccos "arccos" 1 1;
    Arcsin "arcsin" 1 1;
    Arctan "arctan" 1 1;
    Cos "cos" 1 1;
    Cosh "cosh" 1 1;
    Exp "exp" 1 1;
    Int "int" 1 1;
    Ln "ln" 1 1;
    Log10 "log10" 1 1;
    Log "log" 1 2;
    Round "round" 1 1;
    Sign "sign" 1 1;
    Sin "sin" 1 1;
    Sinh "sinh" 1 1;
    Sqrt "sqrt" 1 1;
    Tan "tan" 1 1;
    Tanh "tanh" 1 1;
    Trunc "trunc" 1 1;
    Game "game" 1 1;
    // Of a few, element by element.
    Power "power" 2 2;
    Quantum "quantum" 2 2;
    Rem "rem" 2 2;
    Modulo "modulo" 2 2;
    SafeDiv "safediv" 2 3;
    Sshape "sshape" 3 3;
    // By the clock.
    Pulse "pulse" 2 3;
    Ramp "ramp" 2 3;
    Step "step" 2 2;
    Time "time" 0 0;
    TimeStep "time_step" 0 0;
    Dt "dt" 0 0;
    InitialTime "initial_time" 0 0;
    StartTime "starttime" 0 0;
    FinalTime "final_time" 0 0;
    StopTime "stoptime" 0 0;
    Pi "pi" 0 0;
    Inf "inf" 0 0;
    // Of two values, or of all in one array.
    Max "max" 1 2;
    Min "min" 1 2;
    Mean "mean" 1 255;
    // Of all in an array.
    Sum "sum" 1 1;
    Prod "prod" 1 1;
    Size "size" 1 1;
    Stddev "stddev" 1 1;
    VectorSelect "vector_select" 5 5;
    // From arrays to an array.
    VectorElmMap "vector_elm_map" 2 2;
    VectorSortOrder "vector_sort_order" 2 2;
    Rank "rank" 2 2;
    AllocateAvailable "allocate_available" 3 3;
    AllocateByPriority "allocate_by_priority" 5 5;
    // In a table, which the first argument names.
    Lookup "lookup" 2 2;
    LookupForward "lookup_forward" 2 2;
    LookupBackward "lookup_backward" 2 2;
    LookupExtrapolate "lookup_extrapolate" 2 2;
    LookupMean "lookupmean" 1 2;
    // Of what was.
    Previous "previous" 1 2;
    Init "init" 1 1;
    Delay "delay" 2 3;
    // Whether the model's own variable of that name is given its value from
    // outside.
    IsModuleInput "ismoduleinput" 1 1;
}

/// How a function takes one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// A value, for each element of the equation it is in.
    Scalar,
    /// An array. `whole` says what a name of the equation's own dimension means in it:
    /// that whole dimension (`VECTOR SORT ORDER(x[D], 1)` over `D` sorts all of `x`),
    /// or the element that is being worked out (`SUM(m[D, *])` is the sum of a row).
    Array { whole: bool },
}

impl Function {
    /// The function of a name in letters of either case.
    pub fn named(name: &str) -> Option<Function> {
        let is_it = |f: &&Function| f.name().eq_ignore_ascii_case(name);
        Function::ALL.iter().find(is_it).copied()
    }

    pub fn sym(self) -> Sym {
        Sym(self as u32)
    }

    /// The function a name is of, if it is a function's.
    pub fn from_sym(s: Sym) -> Option<Function> {
        Function::ALL.get(s.0 as usize).copied()
    }

    /// The function it is another name of, or it itself.
    pub fn meaning(self) -> Function {
        match self {
            Function::Dt => Function::TimeStep,
            Function::StartTime => Function::InitialTime,
            Function::StopTime => Function::FinalTime,
            f => f,
        }
    }

    /// How it takes the argument at `position` of a call with `given` of them.
    pub fn takes(self, position: usize, given: usize) -> ArgKind {
        use Function as F;
        let whole = match self {
            F::VectorElmMap | F::AllocateAvailable | F::AllocateByPriority => 2,
            F::VectorSortOrder | F::Rank => 1,
            _ => 0,
        };
        if position < whole {
            ArgKind::Array { whole: true }
        } else if position < self.reduced(given) {
            ArgKind::Array { whole: false }
        } else {
            ArgKind::Scalar
        }
    }

    /// How many of its arguments, from the first, a call with `given` of them
    /// makes one value of. What it does with another it does for each element.
    ///
    /// - XMILE 1.0 section 3.7.1.3 has `MAX(A)`, `MIN(A)` and `MEAN(A)` of an array
    ///   beside the `MAX(x, y)` and `MIN(x, y)` of section 3.5. `MEAN` of several is
    ///   the mean of the values, whatever is around it: Stella's output for
    ///   `MEAN(1, 2, ..., 9, TIME)` in test/test-models/tests/builtin_mean.
    /// - `VECTOR SELECT` takes the elements that its arguments mark, and a name of the
    ///   equation's dimension is an element: Vensim's `!` marks what is gone through,
    ///   and `q[DimB] = VECTOR SELECT(e[DimA!,DimB], c[DimA!], ...)` in
    ///   test/sdeverywhere/models/vector has a sum for each of `DimB`.
    pub fn reduced(self, given: usize) -> usize {
        use Function as F;
        match self {
            F::Sum | F::Prod | F::Stddev | F::Size => 1,
            F::Max | F::Min | F::Mean if given == 1 => 1,
            F::VectorSelect => 2,
            _ => 0,
        }
    }

    /// Whether it is written without parentheses: the clock's names, and the
    /// constants.
    pub fn is_bare(self) -> bool {
        self.arity().1 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_of_one_function() {
        for f in Function::ALL {
            assert_eq!(f.name(), f.name().to_lowercase());
            assert_eq!(Function::named(&f.name().to_uppercase()), Some(*f));
            assert_eq!(f.meaning().arity(), f.arity());
            assert_eq!(f.meaning().meaning(), f.meaning());
        }
        // `\u{212a}`, the sign of the kelvin, is `k` in lower case.
        for name in ["", "pip", "tim\u{e9}", "ran\u{212a}", "smth1"] {
            assert_eq!(Function::named(name), None, "{name}");
        }
    }

    /// `a` for each argument that is an array worked out for each element, `A` for one
    /// that is taken whole and `.` for a value, by how many are given. Every function
    /// that is not here takes values.
    #[test]
    fn how_each_function_takes_its_arguments() {
        let shown = |f: Function, given: usize| -> String {
            let kind = |at| match f.takes(at, given) {
                ArgKind::Scalar => '.',
                ArgKind::Array { whole: false } => 'a',
                ArgKind::Array { whole: true } => 'A',
            };
            (0..given).map(kind).collect()
        };
        let rows = [
            ("sum", "a"),
            ("prod", "a"),
            ("size", "a"),
            ("stddev", "a"),
            ("max", "a"),
            ("min", "a"),
            ("mean", "a"),
            ("max", ".."),
            ("min", ".."),
            ("mean", "..."),
            ("vector_select", "aa..."),
            ("vector_elm_map", "AA"),
            ("vector_sort_order", "A."),
            ("rank", "A."),
            ("allocate_available", "AA."),
            ("allocate_by_priority", "AA..."),
        ];
        for (name, want) in rows {
            let f = Function::named(name).unwrap();
            assert_eq!(shown(f, want.len()), want, "{name}");
        }
        for f in Function::ALL {
            if rows.iter().all(|(name, _)| *name != f.name()) {
                let most = f.arity().1;
                assert_eq!(shown(*f, most), ".".repeat(most), "{f:?}");
            }
        }
    }
}
