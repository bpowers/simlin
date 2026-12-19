// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The builtin functions: their names, and how many arguments each takes.
//!
//! What a call of one becomes is `lower`'s to say. Functions that keep state of
//! their own, as a smooth does, are models and not builtins (`lower::library`).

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

impl Function {
    /// The function a name is of, if it is a function's.
    pub fn from_sym(s: Sym) -> Option<Function> {
        Function::ALL.get(s.0 as usize).copied()
    }

    /// How many of its arguments, from the first, a call with `given` of them
    /// makes one value of. What it does with another it does for each element.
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
