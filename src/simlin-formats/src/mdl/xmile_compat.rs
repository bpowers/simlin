// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! XMILE-compatible expression formatter.
//!
//! Converts MDL AST expressions to XMILE-compatible equation strings,
//! matching xmutil's `OutputComputable` behaviors including:
//! - Function renames and argument reordering
//! - Name formatting (spaces to underscores)
//! - Number formatting using %g style
//! - Operator formatting with proper spacing

use simlin_base::function::Function;
use std::collections::{HashMap, HashSet};

use crate::mdl::ast::{BinaryOp, CallKind, Expr, LookupTable, Subscript, UnaryOp};
use crate::mdl::builtins::{eq_lower_space, to_lower_space};

/// Context for per-element equation substitution.
/// Maps generic LHS dimension names to specific element names for the
/// current element being expanded. Equivalent to C++ ContextInfo's
/// pLHSElmsGeneric/pLHSElmsSpecific pair.
pub(crate) struct ElementContext {
    /// dimension canonical name -> specific element (space_to_underbar format)
    /// e.g. {"scenario" -> "deterministic", "upper" -> "layer1"}
    pub(crate) substitutions: HashMap<String, String>,
    /// For dimensions NOT directly on the LHS but reachable via subrange
    /// relationships. Maps dim canonical name -> SubrangeMapping.
    pub(crate) subrange_mappings: HashMap<String, SubrangeMapping>,
}

/// Mapping information for resolving subrange references positionally.
pub(crate) struct SubrangeMapping {
    /// The LHS dimension this subrange maps through
    pub(crate) lhs_dim_canonical: String,
    /// Elements of the LHS dimension (in definition order)
    pub(crate) lhs_dim_elements: Vec<String>,
    /// Elements of this subrange (in definition order)
    pub(crate) own_elements: Vec<String>,
}

/// What the names of a file denote, for the spellings that depend on it.
/// Names are in `to_lower_space` form.
#[derive(Default)]
pub(crate) struct NameScope {
    /// Whether these are the names of a macro's equations: what they call `time step`
    /// is the macro's own where it has one, and `TIME STEP$` is the model's.
    pub(crate) is_macro_body: bool,
    /// Every name the model defines with an equation.
    pub(crate) variables: HashSet<String>,
    /// Each named element, with the dimension that owns it and the element,
    /// both as the file declares them.
    pub(crate) elements: HashMap<String, (String, String)>,
    /// The names of the file's macros.
    pub(crate) macros: HashSet<String>,
}

/// What an equation calls the run's clock that Vensim calls `name`, as XMILE does but for
/// `SAVEPER`, which it has no name for and the engine reads; `DT` by that name is one
/// where it is `escaped` as a macro's equations write what is the model's.
fn clock_name(name: &str, escaped: bool) -> Option<&'static str> {
    let clocks = [
        ("time", "TIME"),
        ("initial time", "STARTTIME"),
        ("final time", "STOPTIME"),
        ("time step", "DT"),
        ("saveper", "SAVEPER"),
        ("dt", "DT"),
    ];
    let known = &clocks[..if escaped { 6 } else { 5 }];
    let named = known.iter().find(|(own, _)| eq_lower_space(name, own));
    named.map(|(_, clock)| *clock)
}

/// The number `expr` is written as, with any sign and parentheses.
fn number_literal(expr: &Expr<'_>) -> Option<f64> {
    match expr {
        Expr::Const(value, _) => Some(*value),
        Expr::Paren(inner, _) | Expr::Op1(UnaryOp::Positive, inner, _) => number_literal(inner),
        Expr::Op1(UnaryOp::Negative, inner, _) => number_literal(inner).map(|v| -v),
        _ => None,
    }
}

/// Formats MDL AST expressions as XMILE-compatible equation strings.
#[derive(Clone)]
pub(crate) struct XmileFormatter {
    /// Whether to use TIME as STARTTIME reference
    use_xmile_time_names: bool,
    /// Canonical names of dimensions that are subranges (have maps_to set).
    /// Bang subscripts on these dimensions output "Dim.*" instead of just "*".
    subrange_dims: HashSet<String>,
    /// What the model's names denote, once its symbols and dimensions are
    /// known. Without it a name is formatted as a variable, and a one-argument
    /// call of a name as a call of a table.
    scope: Option<std::sync::Arc<NameScope>>,
}

impl Default for XmileFormatter {
    fn default() -> Self {
        Self::new()
    }
}

impl XmileFormatter {
    pub(crate) fn new() -> Self {
        XmileFormatter {
            use_xmile_time_names: true,
            subrange_dims: HashSet::new(),
            scope: None,
        }
    }

    #[cfg(test)]
    pub fn with_subranges(subrange_dims: HashSet<String>) -> Self {
        XmileFormatter {
            use_xmile_time_names: true,
            subrange_dims,
            scope: None,
        }
    }

    /// Set the subrange dimensions after construction.
    /// Called after dimensions are built to enable proper bang-subscript formatting.
    pub(crate) fn set_subranges(&mut self, subrange_dims: HashSet<String>) {
        self.subrange_dims = subrange_dims;
    }

    /// Say what the model's names denote. Called once a model's symbols and
    /// dimensions are collected; a macro body is a model of its own.
    pub(crate) fn set_scope(&mut self, scope: NameScope) {
        self.scope = Some(std::sync::Arc::new(scope));
    }

    /// The names of the macros the scope knows, empty before it is set.
    pub(crate) fn macro_names(&self) -> HashSet<String> {
        self.scope
            .as_ref()
            .map(|scope| scope.macros.clone())
            .unwrap_or_default()
    }

    /// A bare name that is an element and no variable, as the element's
    /// position in its dimension, `Dimension.Element`, or where that is no word
    /// in quotes as a whole, as `ast::print_ident` spells a path.
    ///
    /// Vensim reads an element's name in an expression as a number
    /// (`IF THEN ELSE(DimA = B, 1, 0)`, whose output is checked in at
    /// `test/test-models/tests/conditional_subscripts`). Which dimension's
    /// position it is for an element several dimensions hold is unverified;
    /// it is taken in the dimension that owns the element
    /// (`convert::element_owners`), the largest.
    fn element_value(&self, name: &str) -> Option<String> {
        let scope = self.scope.as_ref()?;
        let canonical = to_lower_space(name);
        if scope.variables.contains(&canonical) {
            return None;
        }
        let (dimension, element) = scope.elements.get(&canonical)?;
        // The file may have either in quotes of its own.
        let dimension = space_to_underbar(dimension.trim_matches('"'));
        let element = space_to_underbar(element.trim_matches('"'));
        let is_bare = |part: &str| !simlin_base::ast::needs_quoting(part);
        Some(if is_bare(&dimension) && is_bare(&element) {
            format!("{dimension}.{element}")
        } else {
            format!("\"{dimension}\u{b7}{element}\"")
        })
    }

    /// True when a one-argument call of `name` is a call of a table: `name`
    /// is something the model defines. A call of any other name is a call of
    /// a function, one this reader does not know: it is written by name, so
    /// one the engine has (`MEAN`, `PREVIOUS`, which Simlin's own saves call)
    /// is that function, and any other is reported as an unknown function
    /// rather than as a missing variable.
    fn calls_a_table(&self, name: &str) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| scope.variables.contains(&to_lower_space(name)))
    }

    /// True when the model declares a variable named `name`; false when what
    /// the model declares is not yet known.
    fn declares(&self, name: &str) -> bool {
        self.scope
            .as_ref()
            .is_some_and(|scope| scope.variables.contains(&to_lower_space(name)))
    }

    /// True when the model defines nothing named `name`, neither a variable
    /// nor a macro, so a call of it is a call of the function of that name.
    /// False when what the model defines is not yet known.
    fn defines_nothing_named(&self, name: &str) -> bool {
        self.scope.as_ref().is_some_and(|scope| {
            let name = to_lower_space(name);
            !scope.variables.contains(&name) && !scope.macros.contains(&name)
        })
    }

    /// PULSE's width as the length of its window: TIME STEP for a width
    /// passed as 0 (`pulse` arm). A number is decided here; any other width
    /// is decided as the run goes.
    fn pulse_width(&self, width: &Expr<'_>, ctx: Option<&ElementContext>) -> String {
        match number_literal(width) {
            Some(0.0) => "DT".to_owned(),
            Some(_) => format!("({})", self.format_expr_ctx(width, ctx)),
            None => {
                let width = self.format_expr_ctx(width, ctx);
                format!("(IF ({width}) = 0 THEN DT ELSE ({width}))")
            }
        }
    }

    /// Format an expression to an XMILE-compatible string.
    pub(crate) fn format_expr(&self, expr: &Expr<'_>) -> String {
        self.format_expr_ctx(expr, None)
    }

    /// Format an expression with per-element substitution context.
    pub(crate) fn format_expr_with_context(&self, expr: &Expr<'_>, ctx: &ElementContext) -> String {
        self.format_expr_ctx(expr, Some(ctx))
    }

    fn format_expr_ctx(&self, expr: &Expr<'_>, ctx: Option<&ElementContext>) -> String {
        match expr {
            Expr::Const(value, _) => format_number(*value),
            Expr::Var(name, subscripts, _) => self.format_var_ctx(name, subscripts, ctx),
            Expr::App(name, subscripts, args, kind, output_bindings, _) => {
                debug_assert!(
                    output_bindings.is_empty(),
                    "multi-output macro invocations must be materialized by the converter before formatting -- see Phase 4"
                );
                self.format_call_ctx(name, subscripts, args, *kind, ctx)
            }
            Expr::Op1(op, inner, _) => self.format_unary_ctx(*op, inner, ctx),
            Expr::Op2(op, left, right, _) => self.format_binary_ctx(*op, left, right, ctx),
            Expr::Paren(inner, _) => format!("({})", self.format_expr_ctx(inner, ctx)),
            Expr::Literal(lit, _) => {
                // Literals are already quoted in the AST, output as-is for XMILE
                // But xmutil strips quotes from literals in expression output
                lit.to_string()
            }
            // Vensim's `:NA:` is the finite "missing data" sentinel (-2^109),
            // NOT IEEE NaN: it exists so `IF THEN ELSE(x = :NA:, ...)` can test
            // for data existence via ordinary finite equality, and so arithmetic
            // on it stays finite. Emit it as the numeric sentinel literal (which
            // round-trips through the XMILE lexer as a `Const`) rather than the
            // `NAN` keyword, which would lower to a poisoning NaN. (The `NAN`
            // literal emitted elsewhere for the `A FUNCTION OF` placeholder is a
            // separate, structural "no equation" marker and stays NaN.)
            Expr::Na(_) => format_number(simlin_base::float::NA),
        }
    }

    fn format_var_ctx(
        &self,
        name: &str,
        subscripts: &[Subscript<'_>],
        ctx: Option<&ElementContext>,
    ) -> String {
        // A self-reference (the referenced name equals the equation's LHS
        // variable) is emitted as the variable's REAL formatted name, NOT
        // the literal token `self` (issue #559).
        //
        // xmutil emits `self` for self-references (Variable::OutputComputable
        // parity), but the engine only ever reads a *bare* `self` as the
        // enclosing variable, inside `PREVIOUS()`/`SIZE()` arguments. A
        // *subscripted*
        // self-reference -- `self[..]`, the C-LEARN
        // `Emissions with cumulative constraints[COP,tNext] = ... [COP,tPrev]`
        // idiom -- is an `Expr0::Subscript`, whose arm never inspects the
        // identifier, so the literal `self` leaked into dependency analysis
        // as an undefined name (`UnknownDependency`/`DoesNotExist`), even
        // with no cycle present. Emitting the real canonical name (with the
        // resolved subscripts appended below, intact) makes a self-reference
        // an ordinary reference: a well-founded staggered subrange
        // recurrence (`X[next]=f(X[prev])`) flows to element-level
        // resolution, while a genuine same-element self-cycle
        // (`x[a]=x[a]+1`) is still correctly caught by the cycle gate.
        //
        // This is scoped to *ordinary* self-references only. The OTHER
        // `self` source -- the hard-coded literal `SELF` that builtin
        // conversion templates emit, e.g. `SAMPLE IF TRUE(c,in,init)` ->
        // `( IF c THEN in ELSE PREVIOUS(SELF, init) )` (see the
        // `"sample if true"` arm below) -- is deliberately UNTOUCHED: that
        // `SELF` is always inside `PREVIOUS()`, where the engine reads it (the
        // SAMPLE IF TRUE MDL round-trip in
        // `writer.rs::recognize_sample_if_true` depends on it).
        if subscripts.is_empty()
            && let Some(element) = self.element_value(name)
        {
            return element;
        }
        let formatted_name = self.format_name(name);
        if subscripts.is_empty() {
            formatted_name
        } else {
            let subs: Vec<String> = subscripts
                .iter()
                .map(|s| match s {
                    Subscript::Element(n, _) => {
                        if let Some(ctx) = ctx {
                            let canonical = to_lower_space(n);
                            // Direct substitution: dimension name -> specific element
                            if let Some(specific) = ctx.substitutions.get(&canonical) {
                                return specific.clone();
                            }
                            // Subrange resolution: positional mapping through parent
                            if let Some(mapping) = ctx.subrange_mappings.get(&canonical)
                                && let Some(resolved) = Self::resolve_subrange_element(ctx, mapping)
                            {
                                return resolved;
                            }
                        }
                        space_to_underbar(n)
                    }
                    // Bang subscript `dim!` means "iterate over all elements"
                    // For full dimensions -> `*`
                    // For subranges (have maps_to) -> `Dim.*`
                    // Bang subscripts are never substituted.
                    Subscript::BangElement(n, _) => {
                        let canonical = to_lower_space(n);
                        if self.subrange_dims.contains(&canonical) {
                            format!("{}.*", space_to_underbar(n))
                        } else {
                            "*".to_string()
                        }
                    }
                })
                .collect();
            format!("{}[{}]", formatted_name, subs.join(", "))
        }
    }

    /// Resolve a subrange element positionally through a SubrangeMapping.
    /// Given the current context's specific element for the LHS dimension,
    /// find the corresponding element in the subrange by position.
    fn resolve_subrange_element(ctx: &ElementContext, mapping: &SubrangeMapping) -> Option<String> {
        // Get the specific element for the LHS dimension
        let lhs_element = ctx.substitutions.get(&mapping.lhs_dim_canonical)?;
        // Find its position in the LHS dimension's element list
        let pos = mapping
            .lhs_dim_elements
            .iter()
            .position(|e| e == lhs_element)?;
        // Return the corresponding element from the subrange
        mapping.own_elements.get(pos).cloned()
    }

    fn format_name(&self, name: &str) -> String {
        // Pass through opaque GET DIRECT/GET XLS references from the normalizer.
        // These are resolved during data conversion, not formatted as variable names.
        if name.starts_with('{') {
            return name.to_string();
        }

        if self.use_xmile_time_names {
            let is_macro_body = self.scope.as_ref().is_some_and(|scope| scope.is_macro_body);
            let of_model = name.strip_suffix('$').filter(|_| is_macro_body);
            // The engine has one spelling for a variable `saveper` and for the model's,
            // so in a macro that has one the model's cannot be said, and stays as it is
            // written, which is nothing's name.
            let is_own = || {
                let has_one_spelling = eq_lower_space(name, "saveper$");
                let own = of_model.filter(|_| has_one_spelling).unwrap_or(name);
                is_macro_body && self.declares(own)
            };
            if let Some(clock) = clock_name(of_model.unwrap_or(name), of_model.is_some())
                && !is_own()
            {
                return clock.to_string();
            }
        }

        self.quote_reference(name)
    }

    /// Spell an MDL variable name as a REFERENCE inside an emitted equation.
    ///
    /// The MDL importer writes equation text into `datamodel::Equation`, and
    /// that text is read back by *our* equation lexer -- so the quoting rule
    /// here belongs to the equation language, not to MDL, and it is
    /// [`simlin_base::ast::needs_quoting`]: the same predicate `ast::print_ident`
    /// uses. [`quoted_space_to_underbar`] quotes only on `.`, which misses
    /// every other name our lexer cannot read bare (GH #976). Two examples from
    /// the checked-in corpus: `Marg Capital'Energy per Capital` emitted a bare
    /// `'`, which our lexer reads as the TRANSPOSE operator, and
    /// `data revenue k$` emitted a bare `$`, which it cannot read at all.
    ///
    /// Widening is safe in one direction by construction: a name
    /// `needs_quoting` rejects cannot be read bare, so quoting it converts a
    /// broken import into a working one. The `.` case is subsumed rather than
    /// dropped (`.` is not `XID_Continue`), and that one is about IDENTITY as
    /// much as lexing -- a bare `a.b` canonicalizes to the module-separator
    /// `a·b` while the quoted form canonicalizes to the literal-period
    /// sentinel, which is what the definition side produced.
    ///
    /// The keyword clause covers seven of our eight keywords. Vensim reserves
    /// none of them, so `IDch15d.mdl` (which declares `MOD`) and
    /// `test_lookups_funcnames.mdl` (which declares `mod`) are legal Vensim that
    /// imported to an `UnrecognizedToken` on every reference.
    ///
    /// **`nan` is deliberately excluded, and that is a disclosed residual.** Our
    /// importer represents Vensim's `A FUNCTION OF(...)` -- "this variable has no
    /// equation" -- as the stored equation text `NAN`
    /// ([`XmileFormatter::format_call_ctx`]'s "a function of" arm), and the MDL
    /// writer prints that back as a bare `NaN`. Quoting `nan` here would bind
    /// that placeholder to any variable actually named `nan`, so a round trip
    /// would compute the variable's value for a variable that has none. Fixing
    /// it on the writer side does not work either: per Vensim's documentation
    /// `A FUNCTION OF` "is not intended for use in writing equations, and
    /// precludes simulation", so emitting it would produce a file Vensim cannot
    /// run at all -- there is no writer-side spelling that resolves this.
    ///
    /// So a bare `nan` reference naming a declared variable still reads as the
    /// NaN literal: a KNOWN, PRE-EXISTING, silent case, unchanged by this
    /// change, narrower than the seven it fixes, and pinned by
    /// `keyword_ident_tests::a_bare_nan_reference_in_mdl_is_still_the_literal`.
    /// Fixing it properly means changing how the importer represents "no
    /// equation" -- a distinct piece of work.
    fn quote_reference(&self, name: &str) -> String {
        // Spaced as the definition is (`collapse_space`, the normalization
        // `to_lower_space` makes of a definition's name), so a reference
        // names the variable its definition does whatever run of spaces the
        // file writes.
        let result = crate::mdl::builtins::collapse_space(name).replace(' ', "_");
        if name.starts_with('"') && name.ends_with('"') && name.len() > 1 {
            // Already quoted (#846): `collapse_space` stripped the quotes, and
            // the name keeps them.
            return format!("\"{result}\"");
        }
        // `nan` is pure ASCII letters, so the keyword clause is the only reason
        // `needs_quoting` could be rejecting it -- excluding it here cannot
        // suppress a character-class or leading-character rejection.
        if result.eq_ignore_ascii_case("nan") {
            return result;
        }
        // A declared variable named like a zero-argument builtin (`dt = TIME
        // STEP` in Theil_2011.mdl) is quoted so it reads the variable; an
        // undeclared one stays the builtin. The engine's reading, unverified
        // against Vensim.
        let is_bare = Function::named(&result).is_some_and(Function::is_bare);
        if is_bare && !self.declares(name) {
            return result;
        }
        if simlin_base::ast::needs_quoting(&result) {
            format!("\"{}\"", result)
        } else {
            result
        }
    }

    // Each match arm has an inner `if args.len() >= N` guarding access to
    // positional arguments before falling back to the default call formatting
    // below. The uniform per-arm style keeps the transformation comments
    // adjacent to the checks they describe, so we allow the lint here instead
    // of spreading the guard across 17+ pattern lines.
    #[allow(clippy::collapsible_match)]
    fn format_call_ctx(
        &self,
        name: &str,
        subscripts: &[Subscript<'_>],
        args: &[Expr<'_>],
        kind: CallKind,
        ctx: Option<&ElementContext>,
    ) -> String {
        let canonical = to_lower_space(name);

        // Macro-shadowing audit (clearn-residual.AC2.5).
        //
        // Some arms below *restructure* a builtin-named call into a different
        // expression at import time (e.g. `PULSE(s, w)` -> a comparison,
        // `SAMPLE IF TRUE(...)` -> a nested form). That rewrite happens BEFORE
        // compile-time macro resolution, so if a model defines a `:MACRO:` with
        // the same name, the rewrite silently pre-empts it: the macro body and
        // any selector arguments are discarded and the macro never runs. Vensim
        // semantics are the opposite -- a project macro shadows the like-named
        // builtin -- so the macro must reach the compiler as a call.
        //
        // The `ramp from to` arm carried exactly this hazard and was the one
        // C-LEARN tripped; it has been removed so a `RAMP FROM TO(...)` call
        // survives import as `RAMP_FROM_TO(...)` and resolves through the macro
        // path. The other restructuring arms here (notably the multi-word
        // `sample if true`, plus `pulse`/`pulse train`/`zidz`/`xidz`/
        // `get data between times`/etc.) carry the SAME latent hazard but are
        // not currently shadowed by any in-repo model. If a future model
        // defines a macro with one of those names, that arm must be guarded the
        // same way (let the call fall through so macro resolution can apply).
        //
        // Name-preserving renames are SAFE and need no change: `SSHAPE` is
        // handled only by `format_function_name` (it is a genuine 3-arg
        // builtin, not restructured here), so a same-named macro shadows it
        // cleanly. The `ac5_4_macro_shadows_*` tests pin both the multi-word
        // (`RAMP FROM TO`) and single-word (`SSHAPE`) shadowing cases.
        match canonical.as_str() {
            "a function of" => {
                // xmutil emits literal NAN, not NAN(args)
                return "NAN".to_string();
            }
            "if then else" => {
                if args.len() >= 3 {
                    return format!(
                        "( IF {} THEN {} ELSE {} )",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[2], ctx)
                    );
                }
            }
            "log" => {
                // LOG in Vensim: 1 arg = LOG10, 2 args = LOG(x, base) = LN(x)/LN(base)
                if args.len() == 1 {
                    return format!("LOG10({})", self.format_expr_ctx(&args[0], ctx));
                } else if args.len() == 2 {
                    return format!(
                        "(LN({}) / LN({}))",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx)
                    );
                }
            }
            "elmcount" => {
                if !args.is_empty() {
                    return format!("SIZE({})", self.format_expr_ctx(&args[0], ctx));
                }
            }
            "delay n" => {
                // DELAY N(input, dt, init, n) -> DELAYN(input, dt, n, init)
                if args.len() >= 4 {
                    return format!(
                        "DELAYN({}, {}, {}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[3], ctx),
                        self.format_expr_ctx(&args[2], ctx)
                    );
                }
            }
            "smooth n" => {
                // SMOOTH N(input, dt, init, n) -> SMTHN(input, dt, n, init)
                if args.len() >= 4 {
                    return format!(
                        "SMTHN({}, {}, {}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[3], ctx),
                        self.format_expr_ctx(&args[2], ctx)
                    );
                }
            }
            "random normal" => {
                // RANDOM NORMAL(min, max, mean, sd, seed) -> NORMAL(mean, sd, seed, min, max)
                if args.len() >= 5 {
                    return format!(
                        "NORMAL({}, {}, {}, {}, {})",
                        self.format_expr_ctx(&args[2], ctx),
                        self.format_expr_ctx(&args[3], ctx),
                        self.format_expr_ctx(&args[4], ctx),
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx)
                    );
                }
            }
            "quantum" => {
                // QUANTUM(x, q) is the engine's own builtin
                if args.len() >= 2 {
                    return format!(
                        "QUANTUM({}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx)
                    );
                }
            }
            "pulse" => {
                // Vensim's PULSE is on while `time plus` is strictly
                // between start and start + width: "IF THEN ELSE (time plus
                // > start :AND: time plus < (start + width)),1.0,0.0 )" with
                // "time plus = Time + ( TIME STEP / 2.0 )", which Vensim uses
                // "to avoid rounding errors in comparing Time with
                // start+width"; and "if width is passed as 0 it will be
                // treated as though it were the current value of TIME STEP"
                // (vensim.com/documentation/fn_pulse.html). Any other width is
                // the width, so one of half a step or less never fires (the
                // page's equation; unverified in a Vensim run).
                if args.len() >= 2 {
                    let start = self.format_expr_ctx(&args[0], ctx);
                    let end = format!("({start}) + {}", self.pulse_width(&args[1], ctx));
                    return format!(
                        "( IF TIME + DT / 2 > ({start}) AND TIME + DT / 2 < ({end}) THEN 1 ELSE 0 )"
                    );
                }
            }
            "pulse train" => {
                // PULSE TRAIN(start, width, tbetween, end) "returns 1.0,
                // starting at time start, and lasting for interval width and
                // then repeats this pattern every tbetween time ... If the
                // value of tbetween is smaller than width then 1 will be
                // returned between start and end. If width is less than or
                // equal to TIME STEP the pulses will only last one TIME
                // STEP", and Vensim compares `time plus` as for PULSE
                // (vensim.com/documentation/fn_pulse_train.html). The page
                // gives no equation; this one is PULSE's comparison repeated
                // every tbetween with a width of at least TIME STEP. A pulse
                // that starts at end is on at end and no later, as in
                // Vensim's own run of `test/sdeverywhere/models/pulsetrain`
                // (`pulsetrain.dat`); whether `end` is compared with Time or
                // with time plus off the time grid is unverified.
                if args.len() >= 4 {
                    let start = self.format_expr_ctx(&args[0], ctx);
                    let width = self.format_expr_ctx(&args[1], ctx);
                    let interval = self.format_expr_ctx(&args[2], ctx);
                    let end = self.format_expr_ctx(&args[3], ctx);
                    return format!(
                        "( IF TIME + DT / 2 > ({start}) AND TIME <= ({end}) AND \
                         (TIME + DT / 2 - ({start})) MOD ({interval}) < MAX(DT, {width}) THEN 1 ELSE 0 )"
                    );
                }
            }
            "sample if true" => {
                // SAMPLE IF TRUE(cond, input, init) -> ( IF cond THEN input ELSE PREVIOUS(SELF, init) )
                if args.len() >= 3 {
                    return format!(
                        "( IF {} THEN {} ELSE PREVIOUS(SELF, {}) )",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[2], ctx)
                    );
                }
            }
            "allocate by priority" => {
                // ALLOCATE BY PRIORITY with reordered args
                return self.format_allocate_by_priority_ctx(args, ctx);
            }
            "random 0 1" => {
                // RANDOM 0 1() -> UNIFORM(0, 1)
                // Note: xmutil maps this to UNIFORM(0,1) with no additional args
                return "UNIFORM(0, 1)".to_string();
            }
            "random poisson" => {
                // RANDOM POISSON(min, max, mean, sdev, factor, seed)
                // -> POISSON((mean)/DT, seed, min, max) * factor + sdev
                // Note: xmutil uses arg[3] as offset and arg[4] as factor
                if args.len() >= 6 {
                    return format!(
                        "POISSON(({}) / DT, {}, {}, {}) * {} + {}",
                        self.format_expr_ctx(&args[2], ctx),
                        self.format_expr_ctx(&args[5], ctx),
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[4], ctx),
                        self.format_expr_ctx(&args[3], ctx)
                    );
                }
            }
            "time base" => {
                // TIME BASE(t, dt) -> t + (dt) * TIME
                if args.len() >= 2 {
                    let t = self.format_expr_ctx(&args[0], ctx);
                    let dt = self.format_expr_ctx(&args[1], ctx);
                    return format!("{} + ({}) * TIME", t, dt);
                }
            }
            "npv" => {
                // NPV(stream, discount_rate, init_val, factor) passes through as stdlib call
                if args.len() >= 4 {
                    return format!(
                        "NPV({}, {}, {}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[2], ctx),
                        self.format_expr_ctx(&args[3], ctx)
                    );
                }
            }
            "get data between times" => {
                // GET DATA BETWEEN TIMES(var, time, mode) -> lookup variant based on mode
                // mode: 0=interpolate (LOOKUP), -1=backward (LOOKUP_BACKWARD), 1=forward (LOOKUP_FORWARD)
                if args.len() >= 3 {
                    let var_expr = self.format_expr_ctx(&args[0], ctx);
                    let time_expr = self.format_expr_ctx(&args[1], ctx);
                    let mode_expr = self.format_expr_ctx(&args[2], ctx);
                    let mode_trimmed = mode_expr.trim();
                    let lookup_fn = if mode_trimmed == "-1"
                        || mode_trimmed.eq_ignore_ascii_case("backward")
                    {
                        "LOOKUP_BACKWARD"
                    } else if mode_trimmed == "1" || mode_trimmed.eq_ignore_ascii_case("forward") {
                        "LOOKUP_FORWARD"
                    } else if mode_trimmed == "0"
                        || mode_trimmed.eq_ignore_ascii_case("interpolate")
                    {
                        "LOOKUP"
                    } else {
                        // Non-constant or unrecognized mode expression; LOOKUP
                        // (interpolation) is the safest static approximation since
                        // we can't resolve runtime values during conversion.
                        eprintln!(
                            "warning: GET DATA BETWEEN TIMES mode '{}' is not a recognized constant; defaulting to LOOKUP (interpolation)",
                            mode_trimmed
                        );
                        "LOOKUP"
                    };
                    return format!("{}({}, {})", lookup_fn, var_expr, time_expr);
                }
            }
            "zidz" => {
                // ZIDZ(a, b) -> SAFEDIV(a, b)
                if args.len() >= 2 {
                    return format!(
                        "SAFEDIV({}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx)
                    );
                }
            }
            "xidz" => {
                // XIDZ(a, b, x) -> SAFEDIV(a, b, x)
                if args.len() >= 3 {
                    return format!(
                        "SAFEDIV({}, {}, {})",
                        self.format_expr_ctx(&args[0], ctx),
                        self.format_expr_ctx(&args[1], ctx),
                        self.format_expr_ctx(&args[2], ctx)
                    );
                }
            }
            _ => {}
        }

        // Check for lookup invocation (Symbol call with 1 arg)
        if kind == CallKind::Symbol && args.len() == 1 && self.calls_a_table(name) {
            let table_name = self.format_var_ctx(name, subscripts, ctx);
            return format!(
                "LOOKUP({}, {})",
                table_name,
                self.format_expr_ctx(&args[0], ctx)
            );
        }

        // `MOD(a, b)` is not Vensim's (its MODULO truncates); it is how
        // Simlin's MDL writer spells the floored modulus, XMILE's `MOD`
        // operator, which has no Vensim spelling (`mdl::writer`).
        if canonical == "mod" && args.len() == 2 && self.defines_nothing_named(name) {
            return format!(
                "({}) MOD ({})",
                self.format_expr_ctx(&args[0], ctx),
                self.format_expr_ctx(&args[1], ctx)
            );
        }

        // Default function call formatting
        let func_name = self.format_function_name(&canonical);
        let formatted_args: Vec<String> =
            args.iter().map(|a| self.format_expr_ctx(a, ctx)).collect();

        if subscripts.is_empty() {
            format!("{}({})", func_name, formatted_args.join(", "))
        } else {
            let subs: Vec<String> = subscripts
                .iter()
                .map(|s| self.format_subscript(s, ctx))
                .collect();
            format!(
                "{}[{}]({})",
                func_name,
                subs.join(", "),
                formatted_args.join(", ")
            )
        }
    }

    fn format_function_name(&self, canonical: &str) -> String {
        // Map function names to XMILE equivalents
        match canonical {
            "a function of" => "".to_string(),
            "integ" => "INTEG".to_string(),
            "smooth" => "SMTH1".to_string(),
            "smoothi" => "SMTH1".to_string(),
            "smooth3" => "SMTH3".to_string(),
            "smooth3i" => "SMTH3".to_string(),
            "delay1" => "DELAY1".to_string(),
            "delay1i" => "DELAY1".to_string(),
            "delay3" => "DELAY3".to_string(),
            "delay3i" => "DELAY3".to_string(),
            "delay fixed" => "DELAY".to_string(),
            "active initial" => "INIT".to_string(),
            "initial" => "INIT".to_string(),
            "reinitial" => "INIT".to_string(),
            // Vensim's INTEGER and MODULO truncate toward zero
            // (vensim.com/documentation/fn_integer.html, fn_modulo.html;
            // `test/test-models/tests/rounding/output.tab` has
            // INTEGER(-9.9) = -9 and MODULO(-9.9, 3) = -0.9), which the
            // engine's TRUNC and REM do. `INT` and the `MOD` operator are
            // XMILE's, which floor (XMILE 1.0 section 3.3.1 and footnote 7).
            "integer" => "TRUNC".to_string(),
            "modulo" => "REM".to_string(),
            "lookup invert" => "LOOKUPINV".to_string(),
            "random uniform" => "UNIFORM".to_string(),
            "zidz" => "SAFEDIV".to_string(),
            "xidz" => "SAFEDIV".to_string(),
            // The call, not the table, carries the extrapolation
            // (vensim.com/documentation/fn_lookup_extrapolate.html), so it
            // keeps a builtin of its own beside LOOKUP_FORWARD and
            // LOOKUP_BACKWARD rather than becoming a plain LOOKUP.
            "lookup extrapolate" => "LOOKUP_EXTRAPOLATE".to_string(),
            "quantum" => "QUANTUM".to_string(),
            "ramp from to" => "RAMP_FROM_TO".to_string(),
            "sshape" => "SSHAPE".to_string(),
            "npv" => "NPV".to_string(),
            "vmax" => "MAX".to_string(),
            "vmin" => "MIN".to_string(),
            "forecast" => "FORCST".to_string(),
            "random pink noise" => "NORMALPINK".to_string(),
            "vector rank" => "RANK".to_string(),
            "vector select" => "VECTOR SELECT".to_string(),
            "vector elm map" => "VECTOR ELM MAP".to_string(),
            "vector sort order" => "VECTOR SORT ORDER".to_string(),
            "allocate available" => "ALLOCATE AVAILABLE".to_string(),
            "vector reorder" => "VECTOR_REORDER".to_string(),
            // Underscored, as VECTOR_REORDER is: a name with a space does not
            // parse as equation text, so a save wrote it back as raw text.
            "vector lookup" => "VECTOR_LOOKUP".to_string(),
            _ => canonical.to_uppercase().replace(' ', "_"),
        }
    }

    fn format_allocate_by_priority_ctx(
        &self,
        args: &[Expr<'_>],
        ctx: Option<&ElementContext>,
    ) -> String {
        // MDL: ALLOCATE BY PRIORITY(demand, priority, size, width, supply)
        // XMILE: allocate_by_priority(demand, priority, size, width, supply)
        // The engine now handles this as a native builtin, so args pass
        // through in the same order without rewriting to ALLOCATE().
        let formatted: Vec<String> = args.iter().map(|a| self.format_expr_ctx(a, ctx)).collect();
        format!("allocate_by_priority({})", formatted.join(", "))
    }

    /// Format a single subscript with optional context for substitution.
    fn format_subscript(&self, s: &Subscript<'_>, ctx: Option<&ElementContext>) -> String {
        match s {
            Subscript::Element(n, _) => {
                if let Some(ctx) = ctx {
                    let canonical = to_lower_space(n);
                    if let Some(specific) = ctx.substitutions.get(&canonical) {
                        return specific.clone();
                    }
                    if let Some(mapping) = ctx.subrange_mappings.get(&canonical)
                        && let Some(resolved) = Self::resolve_subrange_element(ctx, mapping)
                    {
                        return resolved;
                    }
                }
                space_to_underbar(n)
            }
            Subscript::BangElement(n, _) => {
                let canonical = to_lower_space(n);
                if self.subrange_dims.contains(&canonical) {
                    format!("{}.*", space_to_underbar(n))
                } else {
                    "*".to_string()
                }
            }
        }
    }

    fn format_unary_ctx(
        &self,
        op: UnaryOp,
        inner: &Expr<'_>,
        ctx: Option<&ElementContext>,
    ) -> String {
        let inner_str = self.format_expr_ctx(inner, ctx);
        match op {
            UnaryOp::Positive => format!("+{}", inner_str),
            UnaryOp::Negative => format!("-{}", inner_str),
            UnaryOp::Not => format!(" not {}", inner_str),
        }
    }

    /// Format `left <op> right` as XMILE equation text.
    ///
    /// **No general precedence-aware parenthesization, deliberately.** The
    /// emitted text is the stored datamodel equation, re-read by the XMILE
    /// parser, and the two grammars' *binary* precedence tables disagree:
    /// `mdl::parser` puts `+`/`-` at the LOWEST level and `:AND:` above the
    /// comparisons, so it builds `1 + (2 > 2)` and `2 > (1 :AND: 0)` where Vensim
    /// means `(1 + 2) > 2` and `(2 > 1) :AND: 0`. Emitting the operands *without*
    /// parentheses lets the XMILE grammar re-establish the intended grouping,
    /// which is why the C-LEARN corpus reproduces `Ref.vdf` today. Faithfully
    /// parenthesizing the MDL AST would preserve the wrong grouping. (The MDL
    /// precedence table is the real bug; tracked as GH #914. Until it is fixed,
    /// precedence-free emission is load-bearing, not an oversight.)
    ///
    /// This laundering is only sound where the XMILE grammar's precedence matches
    /// Vensim's, and it is NOT universally true that it does -- only that it does
    /// for the operators reached here. `and` has to bind tighter than `or` there
    /// (`BinaryOp::precedence`): were they one level, the correct MDL tree
    /// `Or(1, And(0, 0))` would be flattened to `1 or 0 and 0` and re-read as
    /// `And(Or(1, 0), 0)`. Two known residuals:
    ///
    /// * `:NOT:` binds tighter than a relational operator in BOTH parsers, so
    ///   `:NOT: 1 > 2` is `(:NOT: 1) > 2` in each -- laundering cannot fix a case
    ///   where both grammars agree with each other and disagree with Vensim.
    /// * Anything else #914 turns up. Adding an operator to this match is a
    ///   commitment that the two grammars agree on its precedence.
    ///
    /// `^` is the exception to the flat-emission rule, handled by
    /// [`paren_exponent_operand`]: its grouping is NOT recoverable from the flat
    /// text, and it does not depend on the disputed binary table.
    fn format_binary_ctx(
        &self,
        op: BinaryOp,
        left: &Expr<'_>,
        right: &Expr<'_>,
        ctx: Option<&ElementContext>,
    ) -> String {
        let left_str = paren_exponent_operand(op, left, self.format_expr_ctx(left, ctx));
        let right_str = self.format_expr_ctx(right, ctx);

        let op_str = match op {
            BinaryOp::Add => " + ",
            BinaryOp::Sub => " - ",
            BinaryOp::Mul => " * ",
            BinaryOp::Div => " / ",
            BinaryOp::Exp => " ^ ",
            BinaryOp::Lt => " < ",
            BinaryOp::Gt => " > ",
            BinaryOp::Lte => " <= ",
            BinaryOp::Gte => " >= ",
            BinaryOp::Eq => " = ",
            BinaryOp::Neq => " <> ",
            BinaryOp::And => " and ",
            BinaryOp::Or => " or ",
        };

        format!("{}{}{}", left_str, op_str, right_str)
    }

    /// Format a lookup table to XMILE graphical function points.
    #[allow(dead_code)]
    pub(crate) fn format_lookup_table(&self, table: &LookupTable) -> (Vec<f64>, Vec<f64>) {
        (table.x_vals.clone(), table.y_vals.clone())
    }
}

/// Group the BASE of a `^` when the flat text would not re-parse to the same
/// tree. Both hazards come from `^` binding tighter than every prefix and
/// associating right-to-left, in the XMILE grammar that reads this output:
///
/// * `Op2(Exp, Op2(Exp, a, b), c)` printed bare is `a ^ b ^ c`, which re-parses
///   right-associatively as `a ^ (b ^ c)` -- `(4^3)^2 = 4096` becomes `262144`;
/// * `Op2(Exp, Op1(Negative, a), b)` printed bare is `-a ^ b`, which re-parses as
///   `-(a ^ b)` -- a sign flip, `(-2)^2 = 4` becomes `-4`.
///
/// The exponent needs nothing (`a ^ -b` and `a ^ b ^ c` are already right), and
/// no other operator is touched -- see [`XmileFormatter::format_binary_ctx`] for
/// why a general precedence rule would be actively wrong here.
///
/// `mdl::parser::parse_power` takes its base from `parse_atom`, so neither shape
/// can reach this function without an intervening `Expr::Paren` (which prints its
/// own parentheses and shields the operand). The guard therefore never fires on
/// reader output -- it exists so the round-trip guarantee is structural rather
/// than a property of the reader that happens to feed it.
fn paren_exponent_operand(parent_op: BinaryOp, base: &Expr<'_>, formatted: String) -> String {
    if !matches!(parent_op, BinaryOp::Exp) {
        return formatted;
    }
    let needs = matches!(base, Expr::Op2(BinaryOp::Exp, _, _, _) | Expr::Op1(_, _, _));
    if needs {
        format!("({formatted})")
    } else {
        formatted
    }
}

/// Format a number to match C++ std::to_chars shortest round-trip representation.
///
/// C++ std::to_chars picks whichever of decimal or scientific notation is
/// shorter. When using scientific notation, it formats the exponent as
/// `e[+-]dd` (explicit sign, at least 2 digits). Rust's `format!("{}", f64)`
/// already gives the shortest decimal representation, so we compare that
/// with our scientific notation format and pick the shorter one.
pub(crate) fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }

    // Rust's Display gives shortest round-trip decimal representation
    let decimal = format!("{}", value);

    // Build scientific notation in C++ to_chars style: e[+-]dd (min 2-digit exponent)
    let scientific = format_scientific(value);

    // Pick the shorter representation (C++ to_chars behavior)
    if scientific.len() < decimal.len() {
        scientific
    } else {
        decimal
    }
}

/// Format a value in scientific notation matching C++ to_chars exponent style.
/// Exponent is formatted as `e[+-]dd` with explicit sign and minimum 2 digits.
fn format_scientific(value: f64) -> String {
    // Use Rust's {:e} to get exact mantissa + exponent, then reformat the exponent
    let s = format!("{:e}", value);
    // s is like "3.1536e-15" or "1e6" or "-8e-5"
    if let Some(e_pos) = s.find('e') {
        let mantissa = &s[..e_pos];
        let exp_str = &s[e_pos + 1..];
        let exp: i32 = exp_str.parse().unwrap_or(0);

        let exp_sign = if exp >= 0 { '+' } else { '-' };
        let exp_abs = exp.unsigned_abs();
        if exp_abs >= 100 {
            format!("{}e{}{}", mantissa, exp_sign, exp_abs)
        } else {
            format!("{}e{}{:02}", mantissa, exp_sign, exp_abs)
        }
    } else {
        s
    }
}

/// Replace spaces with underscores in a name.
pub(crate) fn space_to_underbar(name: &str) -> String {
    name.replace(' ', "_")
}

/// Replace spaces with underscores, quoting if the name contains periods.
///
/// This is the DEFINITION-side spelling: it produces a `datamodel` variable
/// *ident* (see `mdl::convert::helpers::variable_ident`), which is a name and
/// not equation text. A reference to that variable inside an equation goes
/// through [`XmileFormatter::quote_reference`] instead, because that text has to
/// survive our own lexer.
pub(crate) fn quoted_space_to_underbar(name: &str) -> String {
    let result = name.replace(' ', "_");
    if result.contains('.') && !result.starts_with('"') {
        format!("\"{}\"", result)
    } else {
        result
    }
}

/// Simplified unit representation with separate numerator/denominator.
/// This mirrors xmutil's UnitExpression with vNumerator/vDenominator vectors.
struct SimplifiedUnit {
    numerator: Vec<String>,
    denominator: Vec<String>,
}

impl SimplifiedUnit {
    fn new() -> Self {
        SimplifiedUnit {
            numerator: Vec::new(),
            denominator: Vec::new(),
        }
    }

    /// Simplify by canceling matching terms between numerator and denominator.
    fn simplify(&mut self) {
        let mut i = 0;
        while i < self.numerator.len() {
            if let Some(j) = self
                .denominator
                .iter()
                .position(|d| d == &self.numerator[i])
            {
                self.numerator.remove(i);
                self.denominator.remove(j);
                // Don't increment i - next element shifted into position
            } else {
                i += 1;
            }
        }
    }

    /// Format in xmutil-compatible canonical form.
    fn format(&self) -> String {
        let num = if self.numerator.is_empty() {
            "1".to_string()
        } else {
            self.numerator.join("*")
        };

        if self.denominator.is_empty() {
            num
        } else if self.denominator.len() == 1 {
            format!("{}/{}", num, self.denominator[0])
        } else {
            // Multiple denominators: use "/(A*B)" form like xmutil
            format!("{}/({})", num, self.denominator.join("*"))
        }
    }
}

/// Flatten a UnitExpr tree into a SimplifiedUnit with numerator/denominator lists.
fn flatten_unit_expr(
    expr: &crate::mdl::ast::UnitExpr<'_>,
    is_denominator: bool,
    result: &mut SimplifiedUnit,
) {
    use crate::mdl::ast::UnitExpr;
    match expr {
        UnitExpr::Unit(name, _) => {
            let name = space_to_underbar(name);
            if is_denominator {
                result.denominator.push(name);
            } else {
                result.numerator.push(name);
            }
        }
        UnitExpr::Mul(left, right, _) => {
            // Both sides go to same list (numerator or denominator)
            flatten_unit_expr(left, is_denominator, result);
            flatten_unit_expr(right, is_denominator, result);
        }
        UnitExpr::Div(left, right, _) => {
            // Left goes to current list, right goes to opposite
            flatten_unit_expr(left, is_denominator, result);
            flatten_unit_expr(right, !is_denominator, result);
        }
    }
}

/// Format a unit expression to a simplified, canonical string.
///
/// This mirrors xmutil's UnitExpression::GetEquationString() behavior:
/// - Flattens to numerator/denominator lists
/// - Cancels matching terms (e.g., "A/A" -> "1")
/// - Outputs canonical form with "/(X*Y)" for compound denominators
pub(crate) fn format_unit_expr(expr: &crate::mdl::ast::UnitExpr<'_>) -> String {
    let mut simplified = SimplifiedUnit::new();
    flatten_unit_expr(expr, false, &mut simplified);
    simplified.simplify();
    simplified.format()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl::ast::Loc;
    use std::borrow::Cow;

    fn loc() -> Loc {
        Loc::default()
    }

    #[test]
    fn test_format_number_zero() {
        assert_eq!(format_number(0.0), "0");
    }

    #[test]
    fn test_format_number_integer() {
        assert_eq!(format_number(42.0), "42");
    }

    #[test]
    fn test_format_number_decimal() {
        assert_eq!(format_number(3.14258), "3.14258");
    }

    #[test]
    fn test_format_number_trailing_zeros() {
        assert_eq!(format_number(1.50), "1.5");
    }

    #[test]
    fn test_format_number_scientific_large() {
        // C++ to_chars uses scientific with e+dd format for large values
        assert_eq!(format_number(1e6), "1e+06");
        assert_eq!(format_number(1e9), "1e+09");
        assert_eq!(format_number(5.1e14), "5.1e+14");
    }

    #[test]
    fn test_format_number_scientific_small() {
        // C++ to_chars uses scientific with e-dd format for small values
        assert_eq!(format_number(8e-5), "8e-05");
        assert_eq!(format_number(2.01e-5), "2.01e-05");
        assert_eq!(format_number(1.3264e-6), "1.3264e-06");
        assert_eq!(format_number(5.68e-9), "5.68e-09");
        assert_eq!(format_number(3.1536e-15), "3.1536e-15");
    }

    #[test]
    fn test_format_number_boundary_decimal_vs_scientific() {
        // Values that are shorter in decimal remain decimal
        assert_eq!(format_number(100.0), "100");
        assert_eq!(format_number(0.001), "0.001");
        // 0.0001 is 6 chars, 1e-04 is 5 chars: scientific wins
        assert_eq!(format_number(0.0001), "1e-04");
        // Negative values
        assert_eq!(format_number(-42.0), "-42");
    }

    #[test]
    fn test_space_to_underbar() {
        assert_eq!(space_to_underbar("my variable"), "my_variable");
        assert_eq!(space_to_underbar("no_spaces"), "no_spaces");
    }

    #[test]
    fn test_quoted_space_to_underbar() {
        assert_eq!(quoted_space_to_underbar("simple"), "simple");
        assert_eq!(quoted_space_to_underbar("my variable"), "my_variable");
        assert_eq!(
            quoted_space_to_underbar("var.with.dots"),
            "\"var.with.dots\""
        );
    }

    #[test]
    fn test_format_const() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Const(42.5, loc());
        assert_eq!(formatter.format_expr(&expr), "42.5");
    }

    #[test]
    fn test_format_var_simple() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(Cow::Borrowed("my variable"), vec![], loc());
        assert_eq!(formatter.format_expr(&expr), "my_variable");
    }

    #[test]
    fn test_format_var_subscripted() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(
            Cow::Borrowed("arr"),
            vec![
                Subscript::Element(Cow::Borrowed("DimA"), loc()),
                Subscript::Element(Cow::Borrowed("DimB"), loc()),
            ],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "arr[DimA, DimB]");
    }

    #[test]
    fn test_format_binary_add() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Op2(
            BinaryOp::Add,
            Box::new(Expr::Var(Cow::Borrowed("a"), vec![], loc())),
            Box::new(Expr::Var(Cow::Borrowed("b"), vec![], loc())),
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "a + b");
    }

    /// The `^` base must be grouped when the flat text would re-parse to a
    /// different tree. `mdl::parser` cannot build either shape without an
    /// intervening `Expr::Paren`, so this pins a structural guarantee rather than
    /// a live repro -- and the corpus text is unchanged.
    #[test]
    fn test_format_exponent_base_is_grouped() {
        let formatter = XmileFormatter::new();
        let v = |n: &'static str| Expr::Var(Cow::Borrowed(n), vec![], loc());
        let op2 = |op, l, r| Expr::Op2(op, Box::new(l), Box::new(r), loc());

        // `^` associates right-to-left, so a LEFT `^` operand needs parens.
        assert_eq!(
            formatter.format_expr(&op2(
                BinaryOp::Exp,
                op2(BinaryOp::Exp, v("a"), v("b")),
                v("c")
            )),
            "(a ^ b) ^ c"
        );
        assert_eq!(
            formatter.format_expr(&op2(
                BinaryOp::Exp,
                v("a"),
                op2(BinaryOp::Exp, v("b"), v("c"))
            )),
            "a ^ b ^ c"
        );
        // A prefixed BASE needs parens (a prefix binds looser than `^`); the
        // exponent does not.
        let neg = |e| Expr::Op1(UnaryOp::Negative, Box::new(e), loc());
        assert_eq!(
            formatter.format_expr(&op2(BinaryOp::Exp, neg(v("a")), v("b"))),
            "(-a) ^ b"
        );
        assert_eq!(
            formatter.format_expr(&op2(BinaryOp::Exp, v("a"), neg(v("b")))),
            "a ^ -b"
        );
        // No other operator is parenthesized: the precedence-free emission is
        // load-bearing (see `format_binary_ctx`). A stacked prefix stays bare
        // (#912 -- the XMILE parser accepts `--a`).
        assert_eq!(
            formatter.format_expr(&op2(
                BinaryOp::Add,
                v("a"),
                op2(BinaryOp::Add, v("b"), v("c"))
            )),
            "a + b + c"
        );
        assert_eq!(
            formatter.format_expr(&op2(
                BinaryOp::Gt,
                v("a"),
                op2(BinaryOp::And, v("b"), v("c"))
            )),
            "a > b and c"
        );
        assert_eq!(formatter.format_expr(&neg(neg(v("a")))), "--a");
        assert_eq!(
            formatter.format_expr(&neg(op2(BinaryOp::Exp, v("a"), v("b")))),
            "-a ^ b"
        );
    }

    #[test]
    fn test_format_unary_negative() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Op1(
            UnaryOp::Negative,
            Box::new(Expr::Var(Cow::Borrowed("x"), vec![], loc())),
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "-x");
    }

    #[test]
    fn test_format_if_then_else() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("IF THEN ELSE"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("cond"), vec![], loc()),
                Expr::Const(1.0, loc()),
                Expr::Const(0.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "( IF cond THEN 1 ELSE 0 )");
    }

    #[test]
    fn test_format_log_one_arg() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("LOG"),
            vec![],
            vec![Expr::Var(Cow::Borrowed("x"), vec![], loc())],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "LOG10(x)");
    }

    #[test]
    fn test_format_log_two_args() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("LOG"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("x"), vec![], loc()),
                Expr::Const(2.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "(LN(x) / LN(2))");
    }

    #[test]
    fn test_format_time_name() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(Cow::Borrowed("Time"), vec![], loc());
        assert_eq!(formatter.format_expr(&expr), "TIME");
    }

    #[test]
    fn test_format_initial_time_name() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(Cow::Borrowed("INITIAL TIME"), vec![], loc());
        assert_eq!(formatter.format_expr(&expr), "STARTTIME");
    }

    #[test]
    fn test_format_paren() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Paren(
            Box::new(Expr::Op2(
                BinaryOp::Add,
                Box::new(Expr::Var(Cow::Borrowed("a"), vec![], loc())),
                Box::new(Expr::Var(Cow::Borrowed("b"), vec![], loc())),
                loc(),
            )),
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "(a + b)");
    }

    #[test]
    fn test_format_logical_operators() {
        let formatter = XmileFormatter::new();
        let expr = Expr::Op2(
            BinaryOp::And,
            Box::new(Expr::Var(Cow::Borrowed("a"), vec![], loc())),
            Box::new(Expr::Var(Cow::Borrowed("b"), vec![], loc())),
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "a and b");
    }

    #[test]
    fn test_format_quantum() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("QUANTUM"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("x"), vec![], loc()),
                Expr::Const(0.5, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "QUANTUM(x, 0.5)");
    }

    #[test]
    fn test_format_random_0_1() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("RANDOM 0 1"),
            vec![],
            vec![],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "UNIFORM(0, 1)");
    }

    #[test]
    fn test_format_zidz() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("ZIDZ"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("a"), vec![], loc()),
                Expr::Var(Cow::Borrowed("b"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "SAFEDIV(a, b)");
    }

    #[test]
    fn test_format_xidz() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("XIDZ"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("a"), vec![], loc()),
                Expr::Var(Cow::Borrowed("b"), vec![], loc()),
                Expr::Const(1.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "SAFEDIV(a, b, 1)");
    }

    #[test]
    fn a_call_of_mod_the_model_does_not_define_is_the_floored_modulus() {
        let call = || {
            Expr::App(
                Cow::Borrowed("MOD"),
                vec![],
                vec![
                    Expr::Var(Cow::Borrowed("a"), vec![], loc()),
                    Expr::Const(3.0, loc()),
                ],
                CallKind::Symbol,
                vec![],
                loc(),
            )
        };
        let scoped = |variables: &[&str], macros: &[&str]| {
            let mut formatter = XmileFormatter::new();
            formatter.set_scope(NameScope {
                is_macro_body: false,
                variables: variables.iter().map(|v| v.to_string()).collect(),
                elements: HashMap::new(),
                macros: macros.iter().map(|m| m.to_string()).collect(),
            });
            formatter.format_expr(&call())
        };
        assert_eq!(scoped(&["a"], &[]), "(a) MOD (3)");
        // A variable or a macro of the name is what the call calls.
        assert_eq!(scoped(&["a", "mod"], &[]), "MOD(a, 3)");
        assert_eq!(scoped(&["a"], &["mod"]), "MOD(a, 3)");
        // Before the model's names are known, nothing is assumed of them.
        assert_eq!(XmileFormatter::new().format_expr(&call()), "MOD(a, 3)");
    }

    #[test]
    fn test_format_pulse() {
        // The window is the width, TIME STEP for a width of 0, decided as the
        // run goes for a width that is not a number.
        let formatter = XmileFormatter::new();
        let pulse = |width: Expr<'static>| {
            Expr::App(
                Cow::Borrowed("PULSE"),
                vec![],
                vec![Expr::Const(5.0, loc()), width],
                CallKind::Builtin,
                vec![],
                loc(),
            )
        };
        let rows = [
            (Expr::Const(2.0, loc()), "((5) + (2))"),
            (Expr::Const(0.0, loc()), "((5) + DT)"),
            (
                Expr::Op1(UnaryOp::Negative, Box::new(Expr::Const(0.0, loc())), loc()),
                "((5) + DT)",
            ),
            (
                Expr::Var(Cow::Borrowed("w"), vec![], loc()),
                "((5) + (IF (w) = 0 THEN DT ELSE (w)))",
            ),
        ];
        for (width, window) in rows {
            assert_eq!(
                formatter.format_expr(&pulse(width)),
                format!("( IF TIME + DT / 2 > (5) AND TIME + DT / 2 < {window} THEN 1 ELSE 0 )")
            );
        }
    }

    #[test]
    fn test_format_pulse_train() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("PULSE TRAIN"),
            vec![],
            vec![
                Expr::Const(1.0, loc()),
                Expr::Const(0.5, loc()),
                Expr::Const(5.0, loc()),
                Expr::Const(20.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "( IF TIME + DT / 2 > (1) AND TIME <= (20) AND (TIME + DT / 2 - (1)) MOD (5) < MAX(DT, 0.5) THEN 1 ELSE 0 )"
        );
    }

    #[test]
    fn test_format_time_base() {
        // TIME BASE(t, dt) -> t + (dt) * TIME
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("TIME BASE"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("t"), vec![], loc()),
                Expr::Var(Cow::Borrowed("dt"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "t + (dt) * TIME");
    }

    #[test]
    fn test_format_allocate_by_priority() {
        // ALLOCATE BY PRIORITY(demand[region], priority, ignore, width, supply)
        // -> allocate_by_priority(demand[region], priority, 0, width, supply)
        // The engine now handles this as a native builtin with args in MDL order.
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("ALLOCATE BY PRIORITY"),
            vec![],
            vec![
                // demand[region]
                Expr::Var(
                    Cow::Borrowed("demand"),
                    vec![Subscript::Element(Cow::Borrowed("region"), loc())],
                    loc(),
                ),
                // priority
                Expr::Var(Cow::Borrowed("priority"), vec![], loc()),
                // ignore (unused in output)
                Expr::Const(0.0, loc()),
                // width
                Expr::Var(Cow::Borrowed("width"), vec![], loc()),
                // supply
                Expr::Var(Cow::Borrowed("supply"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "allocate_by_priority(demand[region], priority, 0, width, supply)"
        );
    }

    #[test]
    fn test_format_allocate_by_priority_multidim() {
        // ALLOCATE BY PRIORITY(demand[region, product], priority, ignore, width, supply)
        // -> allocate_by_priority(demand[region, product], priority, 0, width, supply)
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("ALLOCATE BY PRIORITY"),
            vec![],
            vec![
                // demand[region, product]
                Expr::Var(
                    Cow::Borrowed("demand"),
                    vec![
                        Subscript::Element(Cow::Borrowed("region"), loc()),
                        Subscript::Element(Cow::Borrowed("product"), loc()),
                    ],
                    loc(),
                ),
                // priority
                Expr::Var(Cow::Borrowed("priority"), vec![], loc()),
                // ignore (unused in output)
                Expr::Const(0.0, loc()),
                // width
                Expr::Var(Cow::Borrowed("width"), vec![], loc()),
                // supply
                Expr::Var(Cow::Borrowed("supply"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "allocate_by_priority(demand[region, product], priority, 0, width, supply)"
        );
    }

    #[test]
    fn test_format_a_function_of() {
        // A FUNCTION OF(x, y) -> NAN (literal, not NAN(x, y))
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("A FUNCTION OF"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("x"), vec![], loc()),
                Expr::Var(Cow::Borrowed("y"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "NAN");
    }

    #[test]
    fn vensims_truncating_functions_are_not_the_flooring_ones() {
        // INTEGER and MODULO truncate toward zero; `INT` and `MOD` floor.
        let formatter = XmileFormatter::new();
        let call = |name: &'static str, args: Vec<Expr<'static>>| {
            Expr::App(
                Cow::Borrowed(name),
                vec![],
                args,
                CallKind::Builtin,
                vec![],
                loc(),
            )
        };
        let x = || Expr::Var(Cow::Borrowed("x"), vec![], loc());
        assert_eq!(
            formatter.format_expr(&call("INTEGER", vec![x()])),
            "TRUNC(x)"
        );
        assert_eq!(
            formatter.format_expr(&call("MODULO", vec![x(), Expr::Const(3.0, loc())])),
            "REM(x, 3)"
        );
    }

    #[test]
    fn test_format_lookup_invert() {
        // LOOKUP INVERT(table, value) -> LOOKUPINV(table, value)
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("LOOKUP INVERT"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("my_table"), vec![], loc()),
                Expr::Const(0.5, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "LOOKUPINV(my_table, 0.5)");
    }

    #[test]
    fn test_format_mixed_subscripts() {
        // x[DimA, DimB!] -> x[DimA, *]
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(
            Cow::Borrowed("arr"),
            vec![
                Subscript::Element(Cow::Borrowed("DimA"), loc()),
                Subscript::BangElement(Cow::Borrowed("DimB"), loc()),
            ],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "arr[DimA, *]");
    }

    #[test]
    fn test_format_active_initial() {
        // ACTIVE INITIAL(expr, init) -> INIT(expr, init)
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("ACTIVE INITIAL"),
            vec![],
            vec![
                Expr::Op2(
                    BinaryOp::Mul,
                    Box::new(Expr::Var(Cow::Borrowed("a"), vec![], loc())),
                    Box::new(Expr::Var(Cow::Borrowed("b"), vec![], loc())),
                    loc(),
                ),
                Expr::Const(100.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "INIT(a * b, 100)");
    }

    // M2: Missing XMILE function renames

    #[test]
    fn test_format_vmax_to_max() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VMAX"),
            vec![],
            vec![Expr::Var(Cow::Borrowed("arr"), vec![], loc())],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "MAX(arr)");
    }

    #[test]
    fn test_format_vmin_to_min() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VMIN"),
            vec![],
            vec![Expr::Var(Cow::Borrowed("arr"), vec![], loc())],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "MIN(arr)");
    }

    #[test]
    fn test_format_forecast_to_forcst() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("FORECAST"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("input"), vec![], loc()),
                Expr::Const(10.0, loc()),
                Expr::Const(5.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "FORCST(input, 10, 5)");
    }

    #[test]
    fn test_format_random_pink_noise_to_normalpink() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("RANDOM PINK NOISE"),
            vec![],
            vec![
                Expr::Const(0.0, loc()),
                Expr::Const(1.0, loc()),
                Expr::Const(1.0, loc()),
                Expr::Const(123.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "NORMALPINK(0, 1, 1, 123)");
    }

    #[test]
    fn test_format_reinitial_to_init() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("REINITIAL"),
            vec![],
            vec![Expr::Var(Cow::Borrowed("x"), vec![], loc())],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "INIT(x)");
    }

    #[test]
    fn test_format_vector_select_preserves_spaces() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VECTOR SELECT"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("sel"), vec![], loc()),
                Expr::Var(Cow::Borrowed("vals"), vec![], loc()),
                Expr::Var(Cow::Borrowed("idx"), vec![], loc()),
                Expr::Const(0.0, loc()),
                Expr::Const(1.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        assert!(
            result.starts_with("VECTOR SELECT("),
            "Should be 'VECTOR SELECT(...)' not 'VECTOR_SELECT(...)': {}",
            result
        );
    }

    #[test]
    fn test_format_vector_elm_map_preserves_spaces() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VECTOR ELM MAP"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("vec"), vec![], loc()),
                Expr::Var(Cow::Borrowed("idx"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        assert!(
            result.starts_with("VECTOR ELM MAP("),
            "Should be 'VECTOR ELM MAP(...)': {}",
            result
        );
    }

    #[test]
    fn test_format_vector_sort_order_preserves_spaces() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VECTOR SORT ORDER"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("vec"), vec![], loc()),
                Expr::Const(1.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        assert!(
            result.starts_with("VECTOR SORT ORDER("),
            "Should be 'VECTOR SORT ORDER(...)': {}",
            result
        );
    }

    #[test]
    fn test_format_vector_reorder_uses_underscore() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VECTOR REORDER"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("vec"), vec![], loc()),
                Expr::Var(Cow::Borrowed("order"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        assert!(
            result.starts_with("VECTOR_REORDER("),
            "Should be 'VECTOR_REORDER(...)' with underscore: {}",
            result
        );
    }

    #[test]
    fn test_format_vector_lookup_uses_underscore() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("VECTOR LOOKUP"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("vec"), vec![], loc()),
                Expr::Var(Cow::Borrowed("idx"), vec![], loc()),
                Expr::Const(0.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        assert!(
            result.starts_with("VECTOR_LOOKUP("),
            "Should be 'VECTOR_LOOKUP(...)' with underscore: {}",
            result
        );
    }

    // M3: Bang-subscript formatting

    #[test]
    fn test_bang_subscript_mixed_regular_and_subrange() {
        // Mixed subscripts: regular element and bang on subrange
        use std::collections::HashSet;
        let mut subranges = HashSet::new();
        subranges.insert("suba".to_string());
        let formatter = XmileFormatter::with_subranges(subranges);

        let expr = Expr::Var(
            Cow::Borrowed("arr"),
            vec![
                Subscript::Element(Cow::Borrowed("DimA"), loc()),
                Subscript::BangElement(Cow::Borrowed("SubA"), loc()),
            ],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "arr[DimA, SubA.*]");
    }

    // Unit expression simplification tests

    #[test]
    fn test_format_unit_expr_simple() {
        use crate::mdl::ast::UnitExpr;
        let unit = UnitExpr::Unit(Cow::Borrowed("Year"), loc());
        assert_eq!(format_unit_expr(&unit), "Year");
    }

    #[test]
    fn test_format_unit_expr_multiplication() {
        use crate::mdl::ast::UnitExpr;
        // A * B -> "A*B"
        let unit = UnitExpr::Mul(
            Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
            Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A*B");
    }

    #[test]
    fn test_format_unit_expr_division() {
        use crate::mdl::ast::UnitExpr;
        // A / B -> "A/B"
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
            Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A/B");
    }

    #[test]
    fn test_format_unit_expr_compound_denominator() {
        use crate::mdl::ast::UnitExpr;
        // A / (B * C) -> "A/(B*C)"
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
            Box::new(UnitExpr::Mul(
                Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
                Box::new(UnitExpr::Unit(Cow::Borrowed("C"), loc())),
                loc(),
            )),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A/(B*C)");
    }

    #[test]
    fn test_format_unit_expr_simplifies_matching_terms() {
        use crate::mdl::ast::UnitExpr;
        // A * B / B -> "A" (B cancels)
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Mul(
                Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
                Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
                loc(),
            )),
            Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A");
    }

    #[test]
    fn test_format_unit_expr_full_cancellation() {
        use crate::mdl::ast::UnitExpr;
        // A / A -> "1"
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
            Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "1");
    }

    #[test]
    fn test_format_unit_expr_space_to_underbar() {
        use crate::mdl::ast::UnitExpr;
        // "My Unit" -> "My_Unit"
        let unit = UnitExpr::Unit(Cow::Borrowed("My Unit"), loc());
        assert_eq!(format_unit_expr(&unit), "My_Unit");
    }

    #[test]
    fn test_format_unit_expr_chained_division() {
        use crate::mdl::ast::UnitExpr;
        // A / B / C -> "A/(B*C)"
        // In the AST, this is: (A / B) / C
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Div(
                Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
                Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
                loc(),
            )),
            Box::new(UnitExpr::Unit(Cow::Borrowed("C"), loc())),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A/(B*C)");
    }

    #[test]
    fn test_format_unit_expr_complex_simplification() {
        use crate::mdl::ast::UnitExpr;
        // (A * B * C) / (B * C) -> "A" (B and C cancel)
        let unit = UnitExpr::Div(
            Box::new(UnitExpr::Mul(
                Box::new(UnitExpr::Mul(
                    Box::new(UnitExpr::Unit(Cow::Borrowed("A"), loc())),
                    Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
                    loc(),
                )),
                Box::new(UnitExpr::Unit(Cow::Borrowed("C"), loc())),
                loc(),
            )),
            Box::new(UnitExpr::Mul(
                Box::new(UnitExpr::Unit(Cow::Borrowed("B"), loc())),
                Box::new(UnitExpr::Unit(Cow::Borrowed("C"), loc())),
                loc(),
            )),
            loc(),
        );
        assert_eq!(format_unit_expr(&unit), "A");
    }

    #[test]
    fn test_format_lookup_with_element_subscript() {
        // LOOKUP(foo[cop], input) should preserve the subscript on the table name
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("my_table"),
            vec![Subscript::Element(Cow::Borrowed("cop"), loc())],
            vec![Expr::Var(Cow::Borrowed("input"), vec![], loc())],
            CallKind::Symbol,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "LOOKUP(my_table[cop], input)");
    }

    #[test]
    fn test_format_lookup_with_bang_subscript() {
        // LOOKUP(foo[*], input) should preserve the bang subscript on the table name
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("my_table"),
            vec![Subscript::BangElement(Cow::Borrowed("DimA"), loc())],
            vec![Expr::Var(Cow::Borrowed("input"), vec![], loc())],
            CallKind::Symbol,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "LOOKUP(my_table[*], input)");
    }

    #[test]
    fn test_format_lookup_without_subscript() {
        // LOOKUP(foo, input) without subscript should remain unchanged
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("my_table"),
            vec![],
            vec![Expr::Var(Cow::Borrowed("input"), vec![], loc())],
            CallKind::Symbol,
            vec![],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "LOOKUP(my_table, input)");
    }

    #[test]
    fn test_bang_subscript_on_subrange_produces_qualified_wildcard() {
        // BangElement on a subrange should produce "subrange_name.*" not "*"
        let subranges: HashSet<String> =
            HashSet::from(["cop developed".to_string(), "cop developing a".to_string()]);
        let formatter = XmileFormatter::with_subranges(subranges);

        let expr = Expr::Var(
            Cow::Borrowed("co2_ff_emissions"),
            vec![Subscript::BangElement(
                Cow::Borrowed("COP Developed"),
                loc(),
            )],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "co2_ff_emissions[COP_Developed.*]"
        );
    }

    #[test]
    fn test_bang_subscript_on_full_dimension_produces_bare_wildcard() {
        // BangElement on a full dimension (not a subrange) should produce "*"
        let subranges: HashSet<String> = HashSet::from(["cop developed".to_string()]);
        let formatter = XmileFormatter::with_subranges(subranges);

        let expr = Expr::Var(
            Cow::Borrowed("co2_ff_emissions"),
            vec![Subscript::BangElement(Cow::Borrowed("COP"), loc())],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "co2_ff_emissions[*]");
    }

    #[test]
    fn test_context_substitution_1d() {
        // y[DimA] with context {dima -> a1} should produce y[a1]
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::from([("dima".to_string(), "a1".to_string())]),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::Var(
            Cow::Borrowed("y"),
            vec![Subscript::Element(Cow::Borrowed("DimA"), loc())],
            loc(),
        );
        assert_eq!(formatter.format_expr_with_context(&expr, &ctx), "y[a1]");
    }

    #[test]
    fn test_context_substitution_2d() {
        // y[DimA, DimB] with context {dima -> a1, dimb -> b2} -> y[a1, b2]
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::from([
                ("dima".to_string(), "a1".to_string()),
                ("dimb".to_string(), "b2".to_string()),
            ]),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::Var(
            Cow::Borrowed("y"),
            vec![
                Subscript::Element(Cow::Borrowed("DimA"), loc()),
                Subscript::Element(Cow::Borrowed("DimB"), loc()),
            ],
            loc(),
        );
        assert_eq!(formatter.format_expr_with_context(&expr, &ctx), "y[a1, b2]");
    }

    #[test]
    fn test_context_no_false_substitution() {
        // y[a1] with context {dima -> a1}: a1 is an element not a dimension,
        // so it shouldn't be in substitutions and should stay as y[a1]
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::from([("dima".to_string(), "a1".to_string())]),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::Var(
            Cow::Borrowed("y"),
            vec![Subscript::Element(Cow::Borrowed("a1"), loc())],
            loc(),
        );
        assert_eq!(formatter.format_expr_with_context(&expr, &ctx), "y[a1]");
    }

    #[test]
    fn test_context_nested_expression() {
        // IF x[DimA] > 0 THEN y[DimA] ELSE z[DimA] with context {dima -> a1}
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::from([("dima".to_string(), "a1".to_string())]),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::App(
            Cow::Borrowed("IF THEN ELSE"),
            vec![],
            vec![
                // x[DimA] > 0
                Expr::Op2(
                    BinaryOp::Gt,
                    Box::new(Expr::Var(
                        Cow::Borrowed("x"),
                        vec![Subscript::Element(Cow::Borrowed("DimA"), loc())],
                        loc(),
                    )),
                    Box::new(Expr::Const(0.0, loc())),
                    loc(),
                ),
                // y[DimA]
                Expr::Var(
                    Cow::Borrowed("y"),
                    vec![Subscript::Element(Cow::Borrowed("DimA"), loc())],
                    loc(),
                ),
                // z[DimA]
                Expr::Var(
                    Cow::Borrowed("z"),
                    vec![Subscript::Element(Cow::Borrowed("DimA"), loc())],
                    loc(),
                ),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr_with_context(&expr, &ctx),
            "( IF x[a1] > 0 THEN y[a1] ELSE z[a1] )"
        );
    }

    #[test]
    fn test_no_context_unchanged() {
        // Calling format_expr (without context) should work identically
        let formatter = XmileFormatter::new();
        let expr = Expr::Var(
            Cow::Borrowed("y"),
            vec![Subscript::Element(Cow::Borrowed("DimA"), loc())],
            loc(),
        );
        assert_eq!(formatter.format_expr(&expr), "y[DimA]");
    }

    #[test]
    fn test_context_subrange_resolution() {
        // x[lower] with context {upper -> layer1} and subrange mapping
        // for "lower" -> positional resolution through "upper"
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::from([("upper".to_string(), "layer1".to_string())]),
            subrange_mappings: HashMap::from([(
                "lower".to_string(),
                SubrangeMapping {
                    lhs_dim_canonical: "upper".to_string(),
                    lhs_dim_elements: vec![
                        "layer1".to_string(),
                        "layer2".to_string(),
                        "layer3".to_string(),
                    ],
                    own_elements: vec![
                        "layer2".to_string(),
                        "layer3".to_string(),
                        "layer4".to_string(),
                    ],
                },
            )]),
        };

        let expr = Expr::Var(
            Cow::Borrowed("y"),
            vec![Subscript::Element(Cow::Borrowed("lower"), loc())],
            loc(),
        );
        // layer1 is at position 0 in upper, so lower[0] = layer2
        assert_eq!(formatter.format_expr_with_context(&expr, &ctx), "y[layer2]");
    }

    #[test]
    fn test_format_self_reference_emits_real_name() {
        // Issue #559: a self-reference emits the variable's REAL
        // formatted name, NOT the literal token `self`. Previously this
        // emitted `self[layer1]` (xmutil Variable::OutputComputable
        // parity), but a subscripted `self[..]` is an `Expr0::Subscript`
        // the engine never resolved, so it leaked as an undefined
        // dependency. Emitting the real name makes it an ordinary
        // reference -- an intentional behavior change, not a silent break.
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::new(),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::Var(
            Cow::Borrowed("Depth at Bottom"),
            vec![Subscript::Element(Cow::Borrowed("layer1"), loc())],
            loc(),
        );
        assert_eq!(
            formatter.format_expr_with_context(&expr, &ctx),
            "Depth_at_Bottom[layer1]"
        );
    }

    #[test]
    fn test_format_non_self_reference_unchanged() {
        // A reference to a different variable should NOT be replaced with "self".
        let formatter = XmileFormatter::new();
        let ctx = ElementContext {
            substitutions: HashMap::new(),
            subrange_mappings: HashMap::new(),
        };

        let expr = Expr::Var(
            Cow::Borrowed("Layer Depth"),
            vec![Subscript::Element(Cow::Borrowed("layer2"), loc())],
            loc(),
        );
        assert_eq!(
            formatter.format_expr_with_context(&expr, &ctx),
            "Layer_Depth[layer2]"
        );
    }

    #[test]
    fn test_format_na_emits_finite_sentinel() {
        // `:NA:` is the finite missing-data sentinel -2^109, not NaN, so the
        // formatter emits the numeric sentinel literal (which round-trips through
        // the XMILE lexer as a finite Const) rather than the poisoning `NAN`
        // keyword. The emitted text must parse back bit-identically to the
        // sentinel.
        let formatter = XmileFormatter::new();
        let expr = Expr::Na(loc());
        let formatted = formatter.format_expr(&expr);
        assert_eq!(formatted, format_number(simlin_base::float::NA));
        assert_ne!(formatted, "NAN");
        assert_eq!(
            formatted.parse::<f64>().unwrap().to_bits(),
            simlin_base::float::NA.to_bits()
        );
    }

    #[test]
    fn test_ramp_from_to_survives_as_macro_call() {
        // `RAMP FROM TO` is not a native builtin: a model that uses it must
        // define a same-named `:MACRO:`, which the compiler takes before any
        // builtin. The formatter
        // must therefore leave the call intact as `RAMP_FROM_TO(...)` so that
        // resolution can apply -- it must NOT rewrite it into a hardcoded
        // linear `(xfrom) + RAMP(slope, tstart, tend)` at import time (which
        // would discard the macro body and its `islinear` selector).
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("ramp from to"),
            vec![],
            vec![
                Expr::Const(0.0, loc()),
                Expr::Const(100.0, loc()),
                Expr::Const(5.0, loc()),
                Expr::Const(15.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);

        // The call survives as a resolvable `RAMP_FROM_TO(...)` invocation
        // (canonicalizes to `ramp_from_to` at compile time).
        assert!(
            result.starts_with("RAMP_FROM_TO("),
            "expected the call to survive as RAMP_FROM_TO(...): {result}"
        );

        // The four argument expressions appear, in order, inside the call.
        let mut search_from = 0usize;
        for arg in ["0", "100", "5", "15"] {
            let rel = result[search_from..]
                .find(arg)
                .unwrap_or_else(|| panic!("arg {arg:?} missing or out of order in: {result}"));
            search_from += rel + arg.len();
        }

        // No top-level linear rewrite: the linearized form contained a bare
        // `RAMP(` call (and a `+`). `RAMP_FROM_TO(` does not match `RAMP(`.
        assert!(
            !result.contains("RAMP("),
            "must not be linearized into a bare RAMP(...) call: {result}"
        );
    }

    #[test]
    fn test_get_data_between_times_mode_zero() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("GET DATA BETWEEN TIMES"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("data var"), vec![], loc()),
                Expr::Var(Cow::Borrowed("Time"), vec![], loc()),
                Expr::Const(0.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "LOOKUP(data_var, TIME)",
            "mode 0 should map to LOOKUP"
        );
    }

    #[test]
    fn test_get_data_between_times_mode_backward() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("GET DATA BETWEEN TIMES"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("data var"), vec![], loc()),
                Expr::Var(Cow::Borrowed("Time"), vec![], loc()),
                Expr::Const(-1.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "LOOKUP_BACKWARD(data_var, TIME)",
            "mode -1 should map to LOOKUP_BACKWARD"
        );
    }

    #[test]
    fn test_get_data_between_times_mode_forward() {
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("GET DATA BETWEEN TIMES"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("data var"), vec![], loc()),
                Expr::Var(Cow::Borrowed("Time"), vec![], loc()),
                Expr::Const(1.0, loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        assert_eq!(
            formatter.format_expr(&expr),
            "LOOKUP_FORWARD(data_var, TIME)",
            "mode 1 should map to LOOKUP_FORWARD"
        );
    }

    #[test]
    fn test_get_data_between_times_non_constant_mode() {
        // When mode is a non-constant expression, we can't resolve at conversion
        // time. The output should still be valid XMILE (defaulting to LOOKUP)
        // but must not silently drop the mode information without any indication.
        let formatter = XmileFormatter::new();
        let expr = Expr::App(
            Cow::Borrowed("GET DATA BETWEEN TIMES"),
            vec![],
            vec![
                Expr::Var(Cow::Borrowed("data var"), vec![], loc()),
                Expr::Var(Cow::Borrowed("Time"), vec![], loc()),
                Expr::Var(Cow::Borrowed("mode var"), vec![], loc()),
            ],
            CallKind::Builtin,
            vec![],
            loc(),
        );
        let result = formatter.format_expr(&expr);
        // Must produce valid XMILE with LOOKUP as fallback
        assert!(
            result.starts_with("LOOKUP("),
            "non-constant mode should default to LOOKUP: {result}"
        );
    }
}
