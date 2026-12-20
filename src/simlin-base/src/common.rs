// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::{error, result};

use crate::ast::Loc;

// Legacy type aliases - to be deprecated
pub type DimensionName = String;
pub type ElementName = String;

/// The hash map keyed by an identifier.
///
/// Every map whose key is an identifier (`Ident<Canonical>`, `CanonicalElementName`,
/// `CanonicalDimensionName`), a reference to one, or a key made of them is one:
/// `scripts/lint-project.sh` refuses the other spellings. So how they hash is decided
/// here once.
///
/// Probe one with an identifier or with a `&str` of the canonical name; both find the
/// same entry, since an identifier hashes as its string does.
///
/// In a release build the hash has no key of its own, so whoever chooses the names can
/// make them collide, and these are names out of a model file. A model is worked on for
/// the person who gave it, who can slow down only their own work. Do not use it for a
/// map whose keys come from anyone else.
pub type IdentMap<K, V> = std::collections::HashMap<K, V, IdentBuildHasher>;

/// How [`IdentMap`] hashes: as std does, with a random key in a build with debug
/// assertions and with none in a release build.
///
/// What a person is given must not depend on a map's order, and the tests that hold us
/// to that make the same thing twice and compare
/// (`simlin-tests/tests/integration/build_determinism.rs`). They see an order that got
/// out only if it differs from one map to the next, which it does only under a random
/// key. In a release build it is a function of the keys, so that it cannot vary even
/// where a sort is missing.
#[derive(Clone, Default)]
pub struct IdentBuildHasher {
    #[cfg(debug_assertions)]
    random: std::hash::RandomState,
}

impl std::hash::BuildHasher for IdentBuildHasher {
    type Hasher = std::hash::DefaultHasher;

    #[cfg(debug_assertions)]
    fn build_hasher(&self) -> Self::Hasher {
        self.random.build_hasher()
    }

    #[cfg(not(debug_assertions))]
    fn build_hasher(&self) -> Self::Hasher {
        std::hash::DefaultHasher::new()
    }
}

/// An identifier as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RawIdent(String);

/// The name of a dimension in canonical form ([`canonicalize`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanonicalDimensionName(Arc<str>);

/// The name of an element of a dimension in canonical form, or those of one element of
/// several dimensions together ([`CanonicalElementName::from_parts`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanonicalElementName(Arc<str>);

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    NoError,      // will never be produced
    DoesNotExist, // the named entity doesn't exist
    XmlDeserialization,
    VensimConversion,
    ProtobufDecode,
    UnrecognizedEof,
    UnrecognizedToken,
    ExtraToken,
    UnclosedComment,
    UnclosedQuotedIdent,
    ExpectedNumber,
    UnknownBuiltin,
    BadBuiltinArgs,
    EmptyEquation,
    BadModuleInputDst,
    NotSimulatable,
    BadTable,
    BadSimSpecs,
    CircularDependency,
    BadDimensionName,
    BadModelName,
    MismatchedDimensions,
    DuplicateVariable,
    UnknownDependency,
    UnitDefinitionErrors,
    Generic,
    ExpectedInteger,
    DuplicateUnit,
    UnitMismatch,
    BadOverride,
    /// A conveyor's transit time is not an integer multiple of DT; the belt is
    /// DT-quantized to the nearest whole slat count. Warning-level
    /// (docs/design/conveyors.md).
    ConveyorTransitNotDtMultiple,
    /// A conveyor's constant linear leak fractions sum above 1. Warning-level;
    /// the primary outflow will be starved (docs/design/conveyors.md).
    ConveyorLeakFractionsExceedOne,
    /// A leak's fraction is a number below 0 or above 1, and counts as the nearer of
    /// the two.
    ConveyorLeakFractionOutsideRange,
    /// A stock's inflow or outflow list names one flow more than once. The
    /// engine integrates each flow once (`datamodel::distinct_stock_flows`,
    /// the engine's rule, unverified against Stella and Vensim), so the
    /// simulated model is not a naive sum over the list as written. Emitted
    /// as a Warning naming the stock and the repeated flows.
    RepeatedStockFlow,
    /// A non-apply-to-all arrayed variable has an `<element>` entry whose
    /// subscript names no declared element combination of the variable's
    /// dimensions. Every consumer of the per-element list (the compiler's
    /// arrayed expansion, per-element graphical-function table layout, and
    /// conveyor per-element init lists) matches entries by exact canonical
    /// key and silently DROPS an unmatched one, so a one-character typo
    /// simulates plausibly-but-wrong with no signal. Warning-level (GH #905).
    UnknownElementSubscript,
    /// A variable's equation is nothing but the NaN literal, so the variable has
    /// no usable equation and every value it produces is NaN.
    ///
    /// This is where Vensim's `A FUNCTION OF(...)` sketch placeholder lands: the
    /// modeller drew the variable and its inputs but has not written the formula
    /// yet, and our MDL importer stores that as the equation text `NAN`. Vensim's
    /// own documentation says the construct "precludes simulation" -- Vensim
    /// refuses to run such a model -- while we compile it, simulate it, and hand
    /// back NaN. A hand-authored XMILE `<eqn>NAN</eqn>` reaches the same place and
    /// means the same thing.
    ///
    /// Warning-level, not Error: the rest of the model is worth simulating, and
    /// `FormattedErrors::push` counts `Error` severity only, so this must not flip
    /// the failure-shaped flags. Its value is ATTRIBUTION -- see `crate::float`'s
    /// module docs for why. A NaN spreads through arithmetic to whatever reads it,
    /// so the modeller's next task is a backward hunt through the dependency graph
    /// for the origin. Naming the one variable the engine knows STRUCTURALLY must
    /// be NaN replaces that entire hunt.
    ///
    /// The spread is through arithmetic only, which is why neither this doc nor
    /// the emitted message claims every downstream variable is NaN: IEEE
    /// comparisons against a NaN are false, so `IF x > 0 THEN 1 ELSE 0` reading a
    /// NaN `x` returns a finite `0` and everything below it is finite too. A
    /// diagnostic that asserted otherwise would send the modeller looking in the
    /// wrong place.
    UnfilledEquation,
    /// A declared element of a non-apply-to-all arrayed variable has no
    /// equation: no `<element>` arm names it and no EXCEPT default applies,
    /// so the compiler's arrayed expansion assigns it a fabricated zero (the
    /// silent wrong number GH #905 left open). Warning-level, naming the
    /// elements: Vensim legitimately defines a subscripted variable on part
    /// of its range (`h[DimA] :EXCEPT: [SubA] = 8` defines `h[A1]` only, and
    /// Vensim's own output -- `test/sdeverywhere/models/except/except.dat`
    /// -- has no `h[A2]` at all), so an Error would refuse real models whose
    /// fabricated zeros nothing reads, while an API-built model that dropped
    /// an arm is told exactly which elements it lost. An arm whose subscript
    /// names nothing is the sibling shape, reported by
    /// [`ErrorCode::UnknownElementSubscript`]; a typo'd arm leaves its
    /// element uncovered, so both fire. The fidelity fix for imported models
    /// is for the MDL reader to declare a partially defined variable over the
    /// subrange its arms cover, so that no fabricated element exists to warn
    /// about (GH #1059).
    MissingElementEquation,
    /// A function that makes one value of an array is given one value of it, as
    /// `SUM(pop)` is in an equation over what `pop` is over: the name alone is there
    /// the value for the equation's element. Warning-level: the model runs, and most
    /// likely means `SUM(pop[*])` (GH #1051).
    ArrayFunctionOfOneValue,
    /// The declared save step is not a whole number of time steps, so the
    /// saved rows are not at their save times: each is the first step at or
    /// after its save time (`results::Specs`), or every step when the save
    /// step is shorter than a time step. Warning-level: the run is what the
    /// specs ask for as nearly as steps allow, and a reader of the rows
    /// should know they are not evenly spaced.
    SaveStepOffTheStepGrid,
    /// A subscript whose index is the same number at every step reads
    /// before the first or past the last element of its dimension -- the
    /// first element of `c[Age - 1]` in an equation for every element of
    /// `Age` -- so the read is not a number. Warning-level, one per element
    /// that reads it, naming that element: the model runs, and the person
    /// gives that element an equation of its own (a chain's first element
    /// usually reads an inflow, not the element before it).
    SubscriptOutOfRange,
    /// Something of a model that is opened, shown, edited and saved, and that no
    /// run is made of: a queue, or the overflow of one. Nothing about the model
    /// is wrong, so no edit of it is refused for this.
    NotSimulated,
    /// A run that began cannot go on from the time it has come to: how long what
    /// enters a conveyor rides came to 0 there. The model compiled, and the rows up
    /// to then are what they are.
    RunStopped,
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        use ErrorCode::*;
        let name = match self {
            NoError => "no_error",
            DoesNotExist => "does_not_exist",
            XmlDeserialization => "xml_deserialization",
            VensimConversion => "vensim_conversion",
            ProtobufDecode => "protobuf_decode",
            UnrecognizedEof => "unrecognized_eof",
            UnrecognizedToken => "unrecognized_token",
            ExtraToken => "extra_token",
            UnclosedComment => "unclosed_comment",
            UnclosedQuotedIdent => "unclosed_quoted_ident",
            ExpectedNumber => "expected_number",
            UnknownBuiltin => "unknown_builtin",
            BadBuiltinArgs => "bad_builtin_args",
            EmptyEquation => "empty_equation",
            BadModuleInputDst => "bad_module_input_dst",
            NotSimulatable => "not_simulatable",
            BadTable => "bad_table",
            BadSimSpecs => "bad_sim_specs",
            CircularDependency => "circular_dependency",
            BadDimensionName => "bad_dimension_name",
            BadModelName => "bad_model_name",
            MismatchedDimensions => "mismatched_dimensions",
            DuplicateVariable => "duplicate_variable",
            UnknownDependency => "unknown_dependency",
            UnitDefinitionErrors => "unit_definition_errors",
            Generic => "generic",
            ExpectedInteger => "expected_integer",
            DuplicateUnit => "duplicate_unit",
            UnitMismatch => "unit_mismatch",
            BadOverride => "bad_override",
            ConveyorTransitNotDtMultiple => "conveyor_transit_not_dt_multiple",
            ConveyorLeakFractionsExceedOne => "conveyor_leak_fractions_exceed_one",
            ConveyorLeakFractionOutsideRange => "conveyor_leak_fraction_outside_range",
            RepeatedStockFlow => "repeated_stock_flow",
            UnknownElementSubscript => "unknown_element_subscript",
            UnfilledEquation => "unfilled_equation",
            MissingElementEquation => "missing_element_equation",
            ArrayFunctionOfOneValue => "array_function_of_one_value",
            SaveStepOffTheStepGrid => "save_step_off_the_step_grid",
            NotSimulated => "not_simulated",
            RunStopped => "run_stopped",
            SubscriptOutOfRange => "subscript_out_of_range",
        };

        write!(f, "{name}")
    }
}

impl ErrorCode {
    /// What this class of failure means, in plain words: the reason a user is
    /// shown when the raising site wrote none of its own. A parse error is the
    /// common case, since its reason is otherwise the source snippet (see
    /// [`EquationError::details`]).
    ///
    /// `Display` is the code's name (`unknown_dependency`), which terminals and
    /// language-model clients match on; this is the sentence a person reads.
    pub fn description(self) -> &'static str {
        use ErrorCode::*;
        match self {
            NoError => "no error",
            DoesNotExist => "the named item does not exist",
            XmlDeserialization => "the file is not a readable XMILE document",
            VensimConversion => "the Vensim model could not be converted",
            ProtobufDecode => "the project data could not be decoded",
            UnrecognizedEof => "the equation ends unexpectedly",
            UnrecognizedToken => "the equation contains unexpected input",
            ExtraToken => "the equation continues past its end",
            UnclosedComment => "a comment is not closed",
            UnclosedQuotedIdent => "a quoted name is not closed",
            ExpectedNumber => "a number is expected",
            UnknownBuiltin => "the equation calls an unknown function",
            BadBuiltinArgs => "a function is called with the wrong arguments",
            EmptyEquation => "the variable has no equation",
            BadModuleInputDst => "a module input's destination is unknown",
            NotSimulatable => "the model has errors and cannot be simulated",
            BadTable => "the graphical function is missing or invalid",
            BadSimSpecs => "the simulation specs are invalid",
            CircularDependency => "the equations depend on each other in a cycle",
            BadDimensionName => "the dimension is unknown",
            BadModelName => "the model is unknown",
            MismatchedDimensions => "the dimensions do not match",
            DuplicateVariable => "the name is already in use",
            UnknownDependency => "the equation refers to an unknown variable",
            UnitDefinitionErrors => "the project's unit definitions have errors",
            Generic => "the engine reported an error",
            ExpectedInteger => "an integer is expected",
            DuplicateUnit => "the unit is defined more than once",
            UnitMismatch => "the units do not match",
            BadOverride => "the value cannot be overridden",
            ConveyorTransitNotDtMultiple => {
                "the conveyor's transit time is not a whole number of time steps"
            }
            ConveyorLeakFractionsExceedOne => "the conveyor's leak fractions add up to more than 1",
            ConveyorLeakFractionOutsideRange => "the leak's fraction is not from 0 to 1",
            RepeatedStockFlow => "a stock lists the same flow more than once",
            UnknownElementSubscript => {
                "an element equation names an element the variable does not have"
            }
            UnfilledEquation => "the equation has not been written yet",
            MissingElementEquation => "some of the variable's elements have no equation",
            ArrayFunctionOfOneValue => "a function of an array is given one value of it",
            SaveStepOffTheStepGrid => "the save step is not a whole number of time steps",
            NotSimulated => "this is opened and saved, but not simulated",
            RunStopped => "the run stopped before its end",
            SubscriptOutOfRange => {
                "a subscript reads before the first or past the last element of a dimension"
            }
        }
    }
}

/// A subscript that runs off one end of a dimension: the dimension, by its
/// canonical name, and which end. A host says it in the model's own words
/// ("there is no Age before Young") from these parts rather than from the
/// error's sentence.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReadPast {
    pub dimension: String,
    /// Before the first element, rather than past the last.
    pub before_first: bool,
}

/// A reference whose dimensions do not agree with those of the variable
/// reading it: the variable it reads, and which dimensions disagree. A host
/// says it in the model's own words ("Total reads Births, which has a value
/// for each Region") from these parts, and offers the edits that resolve it.
///
/// Two ways a read disagrees, told apart by `unpaired`:
/// - the variable read has dimensions the reader has no element of, so the
///   reference names many values where the reader takes one of each
///   (`total = births` once `births` is arrayed over `Region`): `unpaired`
///   holds those dimensions, in the order the variable declares them;
/// - the reference subscripts the variable on more dimensions than it has
///   (`births[North]` once `births` is not arrayed over `Region`):
///   `unpaired` is empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MismatchedRead {
    /// The variable read, by its canonical name.
    pub variable: String,
    /// The variable's dimensions the reader has no element of, by their
    /// canonical names; empty for a reference subscripted past the
    /// variable's dimensions.
    pub unpaired: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EquationError {
    pub start: u16,
    pub end: u16,
    pub code: ErrorCode,
    /// The human-readable reason, when the code and the span do not already
    /// carry it.
    ///
    /// `ErrorCode` names the CLASS of failure and `start..end` points at the
    /// offending text, which simlin-engine's `errors.rs` renders as a
    /// source snippet -- so a parse error needs no reason: the snippet IS the
    /// reason. A site writes `details` when the reason is NOT visible in the
    /// span: the name that did not resolve, the arity a call missed, the
    /// identifier a lowering could not shape. Whatever is written here reaches
    /// the user unchanged, through `Diagnostic` -> `FormattedError::details`
    /// -> the FFI's `SimlinErrorDetail::details`.
    pub details: Option<String>,
    /// The element of an arrayed variable the error is about, as its
    /// canonical key (`CanonicalElementName::from_parts`: `young`,
    /// `nyc,young`): an error in that element's own equation, or one that
    /// shows at that element alone (a read past a dimension's end). `None`
    /// for an error of a scalar's equation, or of the equation every element
    /// follows that every element meets. `start..end` index the element's
    /// own equation when it has one, and otherwise the equation every element
    /// follows.
    pub element: Option<String>,
    /// For `SubscriptOutOfRange`, the dimension the read runs off and which
    /// end; `None` for every other error.
    pub read_past: Option<ReadPast>,
    /// For a `MismatchedDimensions` refusal of one reference, the variable it
    /// reads and the dimensions that disagree, with `start..end` the
    /// reference; `None` for every other error. Boxed, as every error of
    /// every equation carries the field.
    pub mismatched_read: Option<Box<MismatchedRead>>,
}

impl EquationError {
    /// An error whose code and span say everything there is to say.
    pub fn new(code: ErrorCode, start: u16, end: u16) -> Self {
        EquationError {
            start,
            end,
            code,
            details: None,
            element: None,
            read_past: None,
            mismatched_read: None,
        }
    }

    /// An error carrying the reason its raising site had in hand.
    pub fn detailed(code: ErrorCode, start: u16, end: u16, details: impl Into<String>) -> Self {
        EquationError {
            start,
            end,
            code,
            details: Some(details.into()),
            element: None,
            read_past: None,
            mismatched_read: None,
        }
    }
}

impl fmt::Display for EquationError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.details {
            Some(ref details) => {
                write!(f, "{}:{}:{} -- {details}", self.start, self.end, self.code)
            }
            None => write!(f, "{}:{}:{}", self.start, self.end, self.code),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    Import,
    Model,
    Simulation,
    Variable,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Error {
    pub kind: ErrorKind,
    pub code: ErrorCode,
    /// The reason the raising site had in hand, as a complete phrase a user can
    /// read on its own ("there is no model named 'x'", not "x"); `None` when
    /// the code's [`ErrorCode::description`] says everything. It reaches users
    /// unchanged, through [`Error::reason`] and, when the error becomes a
    /// diagnostic, `FormattedError::details`.
    pub details: Option<String>,
}

impl From<Box<dyn std::error::Error>> for Error {
    fn from(err: Box<dyn std::error::Error>) -> Self {
        Error::new(
            ErrorKind::Simulation,
            ErrorCode::Generic,
            Some(err.to_string()),
        )
    }
}

impl Error {
    pub fn new(kind: ErrorKind, code: ErrorCode, details: Option<String>) -> Self {
        Error {
            kind,
            code,
            details,
        }
    }

    /// What went wrong, in plain words: the raising site's reason, or the
    /// code's description when the site wrote none.
    pub fn reason(&self) -> &str {
        self.details
            .as_deref()
            .unwrap_or_else(|| self.code.description())
    }
}

/// An error displays as its [`Error::reason`] alone, so an error wrapped into
/// another's message ("failed to import MDL: {err}") reads as one sentence.
/// Its code is not repeated: a caller that shows the code does so from
/// `Error::code`.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl error::Error for Error {}

pub type Result<T> = result::Result<T, Error>;

/// Reserved sentinel standing in for a *literal period* inside a quoted
/// identifier in canonical form (U+2024 ONE DOT LEADER).
///
/// `canonicalize` must distinguish two uses of `.` in a raw identifier: the
/// module-hierarchy separator (`model.variable`), which maps to the middle
/// dot `·` (U+00B7), and a literal period that is part of a quoted name
/// (`"Goal 1.5 for Temperature"`). A literal period must NOT remain a raw
/// ASCII `.` in the canonical form: `is_canonical` rejects any `.`, so a
/// re-canonicalization pass would treat the now-unquoted period as a module
/// separator and corrupt the identity (issue #559 -- the corrupted
/// `goal_1·5_…` then splits into a phantom submodule and fails to
/// resolve with `DoesNotExist`). Mapping it to a dedicated canonical-stable
/// sentinel that is distinct from `·` makes `canonicalize` idempotent while
/// preserving the literal-vs-separator distinction. `to_source_repr` (via
/// `canonical_to_source`) maps it back to `.` so all user-facing/serialized
/// output is byte-identical to before.
pub(crate) const LITERAL_PERIOD_SENTINEL: char = '\u{2024}';
const LITERAL_PERIOD_SENTINEL_STR: &str = "\u{2024}";

/// Inverse of the period handling in [`canonicalize`]: map both the module
/// separator (`·`) and the literal-period sentinel back to `.` for source /
/// user-facing output. Borrows when neither is present (the common case).
fn canonical_to_source(s: &str) -> Cow<'_, str> {
    if s.contains('·') || s.contains(LITERAL_PERIOD_SENTINEL) {
        Cow::Owned(s.replace(['·', LITERAL_PERIOD_SENTINEL], "."))
    } else {
        Cow::Borrowed(s)
    }
}

/// Whether [`canonicalize`] would leave a name as it is, trimmed as that is.
fn is_canonical(name: &str) -> bool {
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let changes = match c {
            '"' | '.' | ' ' | '\n' | '\r' | '\t' | '\u{00A0}' => true,
            '\\' => matches!(chars.peek(), Some('\\' | 'n' | 'r')),
            // A title-case letter is not upper case, and has a lower case.
            c if c.is_ascii() => c.is_ascii_uppercase(),
            c => !c.to_lowercase().eq([c]),
        };
        if changes {
            return false;
        }
    }
    true
}

/// Canonicalize a variable/model name into a normalized form.
///
/// Returns `Cow::Borrowed` when the input is already canonical (avoiding
/// allocation), or `Cow::Owned` when transformations were needed.
///
/// Note: the borrowed slice may be a sub-slice of the input when there is
/// leading/trailing whitespace but the trimmed content is already canonical.
/// The returned `Cow` borrows from the input `&str` in all borrowed cases.
pub fn canonicalize(name: &str) -> Cow<'_, str> {
    let trimmed = name.trim();
    if is_canonical(trimmed) {
        return Cow::Borrowed(trimmed);
    }
    Cow::Owned(rewritten(trimmed))
}

/// The canonical form of a trimmed name, whether or not it is in it already.
fn rewritten(trimmed: &str) -> String {
    let mut canonical = String::with_capacity(trimmed.len());
    for part in IdentifierPartIterator::new(trimmed) {
        let quoted = part.len() >= 2 && part.starts_with('"') && part.ends_with('"');
        let part = if quoted {
            // A period that is part of the name.
            part[1..part.len() - 1].replace('.', LITERAL_PERIOD_SENTINEL_STR)
        } else {
            // One between a module and its variable.
            part.replace('.', "·")
        };
        let part = part.replace("\\\\", "\\");
        canonical.push_str(&replace_whitespace_with_underscore(&part).to_lowercase());
    }
    canonical
}

/// Join variable names for a user-facing sentence: `'a'`, `'a' and 'b'`,
/// `'a', 'b', and 'c'`. Long lists are truncated to the first three names
/// plus a count, so a macro-instantiated conflict with dozens of sources
/// stays readable.
pub fn join_quoted_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [a] => format!("'{a}'"),
        [a, b] => format!("'{a}' and '{b}'"),
        [a, b, c] => format!("'{a}', '{b}', and '{c}'"),
        [a, b, c, rest @ ..] => {
            format!("'{a}', '{b}', '{c}', and {} more", rest.len())
        }
    }
}

#[test]
fn join_quoted_names_truncates_long_lists() {
    assert_eq!(join_quoted_names(&[]), "");
    assert_eq!(join_quoted_names(&["a"]), "'a'");
    assert_eq!(join_quoted_names(&["a", "b"]), "'a' and 'b'");
    assert_eq!(join_quoted_names(&["a", "b", "c"]), "'a', 'b', and 'c'");
    assert_eq!(
        join_quoted_names(&["a", "b", "c", "d", "e"]),
        "'a', 'b', 'c', and 2 more"
    );
}

#[test]
fn test_canonicalize() {
    // A literal period inside a quoted identifier canonicalizes to the
    // reserved sentinel (U+2024), NOT a raw `.` -- so the result is itself
    // canonical and re-canonicalization is a no-op (#559). The module
    // separator (unquoted `.`) still maps to `·` (line below). Every other
    // assertion in this test is byte-unchanged by the sentinel fix.
    assert_eq!("a\u{2024}b", &*canonicalize("\"a.b\""));
    assert_eq!("a/d·b_\\\"c\\\"", &*canonicalize("\"a/d\".\"b \\\"c\\\"\""));
    assert_eq!("a/d·b_c", &*canonicalize("\"a/d\".\"b c\""));
    assert_eq!("a·b_c", &*canonicalize("a.\"b c\""));
    assert_eq!("a/d·b", &*canonicalize("\"a/d\".b"));
    assert_eq!("quoted", &*canonicalize("\"quoted\""));
    assert_eq!("a_b", &*canonicalize("   a b"));
    assert_eq!("å_b", &*canonicalize("Å\nb"));
    assert_eq!("a_b", &*canonicalize("a \n b"));
    assert_eq!("a·b", &*canonicalize("a.b"));
}

/// Regression for issue #559: a Vensim quoted identifier containing a
/// literal period (e.g. C-LEARN's `"Goal 1.5 for Temperature"`) must
/// canonicalize *idempotently*.
///
/// Before the fix the first pass strips the quotes and keeps the raw `.`
/// (`"a.b"` -> `a.b`), but `is_canonical("a.b")` returns false (it rejects
/// any `.`), so a downstream "ensure canonical" re-pass treats the now
/// unquoted `a.b` as a module path and mis-converts the literal period into
/// the U+00B7 module-hierarchy separator (`a·b`). The variable's own
/// identity then splits at `·` into a phantom submodule and resolution
/// fails with `DoesNotExist`. The invariant
/// `canonicalize(canonicalize(x)) == canonicalize(x)` must hold for ALL
/// inputs, quoted-period names included.
#[test]
fn test_canonicalize_idempotent_quoted_period() {
    for raw in [
        "\"a.b\"",
        "\"a.b c\"",
        "\"Goal 1.5 for Temperature\"",
        "\"goal_1.5_for_temperature\"",
        "\"Fig. 3\"",
        "\"v1.2 target\"",
    ] {
        let once = canonicalize(raw).into_owned();
        let twice = canonicalize(&once).into_owned();
        assert_eq!(
            twice, once,
            "canonicalize not idempotent for {raw:?}: once={once:?}, twice={twice:?}"
        );
        // The corrupting outcome specifically: no raw `.` survives, and the
        // literal period did NOT become the `·` module separator.
        assert!(
            !once.contains('.'),
            "canonical form of {raw:?} still has a raw `.`: {once:?}"
        );
        assert!(
            !once.contains('·'),
            "literal period in {raw:?} was mis-mapped to the `·` module \
             separator: {once:?}"
        );
        // And it round-trips back to a literal `.` for source/display
        // output, so user-facing output is unchanged by the fix.
        let source = canonical_to_source(&once);
        assert!(
            source.contains('.') && !source.contains('·'),
            "source repr of {raw:?} should restore the literal `.`: {source:?}"
        );
    }
}

/// The canonicalize change must ONLY affect identifiers with a literal
/// period inside quotes (#559). Every other input class -- plain idents,
/// the `·` module separator, the `⁚` synthetic separator, unicode,
/// quoted-without-period -- must be byte-for-byte identical to the
/// pre-fix behavior, and the sentinel must never appear in their
/// canonical form. The expected values here are exactly the pre-fix
/// `test_canonicalize` expectations.
#[test]
fn test_canonicalize_non_period_idents_byte_unchanged() {
    let cases: &[(&str, &str)] = &[
        ("hello_world", "hello_world"),
        ("Population", "population"),
        ("a b c", "a_b_c"),
        // Unquoted period = module-hierarchy separator -> `·` (unchanged).
        ("a.b", "a·b"),
        ("model.variable", "model·variable"),
        // `.` between two quoted parts is still a module separator.
        ("\"a/d\".\"b c\"", "a/d·b_c"),
        ("\"a/d\".b", "a/d·b"),
        ("a.\"b c\"", "a·b_c"),
        // Quoted, but NO literal period -> just quote-stripped.
        ("\"quoted\"", "quoted"),
        ("\"b c\"", "b_c"),
        // Synthetic separators and unicode are untouched.
        ("stdlib⁚smth1", "stdlib⁚smth1"),
        ("model·variable", "model·variable"),
        ("café", "café"),
        ("Å\nb", "å_b"),
    ];
    for (raw, expected) in cases {
        let got = canonicalize(raw).into_owned();
        assert_eq!(
            &got, expected,
            "canonicalize({raw:?}) changed: got {got:?}, expected {expected:?}"
        );
        assert!(
            !got.contains(LITERAL_PERIOD_SENTINEL),
            "sentinel leaked into a non-literal-period ident {raw:?}: {got:?}"
        );
        // Idempotent for these too (the invariant is universal).
        assert_eq!(canonicalize(&got).into_owned(), got);
    }
}

#[test]
fn test_canonicalize_returns_borrowed_when_already_canonical() {
    // Already-canonical strings should return Cow::Borrowed
    assert!(matches!(canonicalize("hello_world"), Cow::Borrowed(_)));
    assert!(matches!(canonicalize("population"), Cow::Borrowed(_)));
    assert!(matches!(canonicalize("a_b_c"), Cow::Borrowed(_)));
    assert!(matches!(canonicalize("stdlib⁚smth1"), Cow::Borrowed(_)));
    assert!(matches!(canonicalize("model·variable"), Cow::Borrowed(_)));
    assert!(matches!(canonicalize(""), Cow::Borrowed(_)));

    // Strings with only leading/trailing whitespace still borrow the
    // trimmed slice when the trimmed content is canonical.
    assert!(matches!(canonicalize("  trimmed  "), Cow::Borrowed(_)));

    // The literal-period sentinel form is itself canonical -> Borrowed.
    // This is the idempotency fast path the sentinel mapping relies on.
    assert!(matches!(canonicalize("a\u{2024}b"), Cow::Borrowed(_)));
    assert!(matches!(
        canonicalize("goal_1\u{2024}5_for_temperature"),
        Cow::Borrowed(_)
    ));

    // Non-canonical strings should return Cow::Owned
    assert!(matches!(canonicalize("Hello"), Cow::Owned(_)));
    assert!(matches!(canonicalize("a.b"), Cow::Owned(_)));
    assert!(matches!(canonicalize("a b"), Cow::Owned(_)));
    assert!(matches!(canonicalize("\"quoted\""), Cow::Owned(_)));
    // A quoted-period ident takes the slow path -> Owned (it then maps to
    // the sentinel form asserted Borrowed above).
    assert!(matches!(canonicalize("\"a.b\""), Cow::Owned(_)));
}

#[test]
fn test_is_canonical() {
    assert!(is_canonical("hello_world"));
    assert!(is_canonical("population"));
    assert!(is_canonical("model·variable"));
    assert!(is_canonical("stdlib⁚smth1"));
    assert!(is_canonical(""));
    assert!(is_canonical("a_b_c_123"));
    // The literal-period sentinel (U+2024) is a canonical character: this
    // is precisely why canonicalize is idempotent for quoted-period idents
    // (#559). Contrast with the raw `.` rejection asserted below.
    assert!(is_canonical("a\u{2024}b"));
    assert!(is_canonical("goal_1\u{2024}5_for_temperature"));

    assert!(!is_canonical("Hello"));
    assert!(!is_canonical("a.b"));
    assert!(!is_canonical("a b"));
    assert!(!is_canonical("\"quoted\""));
    assert!(!is_canonical("has\\\\escape"));
    assert!(!is_canonical(" leading"));
    assert!(!is_canonical("trailing "));
    assert!(!is_canonical("a\tb"));
    assert!(!is_canonical("\ttab"));
}

#[test]
fn test_canonicalize_tab_handling() {
    // Tabs should be treated as whitespace and replaced with underscores,
    // matching the behavior for spaces, newlines, etc.
    assert_eq!("a_b", &*canonicalize("a\tb"));
    assert_eq!("a_b_c", &*canonicalize("a\t\tb\tc"));
    assert!(matches!(canonicalize("a\tb"), Cow::Owned(_)));
    // Leading/trailing tabs are stripped by trim()
    assert_eq!("tab", &*canonicalize("\ttab\t"));
}

/// What the steps of a rewrite come to together, each of which could undo another.
#[test]
fn canonicalize_takes_its_steps_in_order() {
    for (name, canonical) in [
        // Two backslashes are one before a line break is looked for.
        ("A\\\\nB", "a_b"),
        ("A\\nB", "a_b"),
        ("A\\", "a\\"),
        // However blank it is, it is one underscore.
        ("A \t\nB", "a_b"),
        ("A\\n\\rB", "a_b"),
        ("A \\n B", "a_b"),
        ("A \\ B", "a_\\_b"),
        ("\"A B\".C", "a_b\u{b7}c"),
        ("Mod.\"Var Name\".Sub", "mod\u{b7}var_name\u{b7}sub"),
        ("  Net Flow  ", "net_flow"),
        ("A. .B", "a\u{b7}_\u{b7}b"),
        // A title-case letter is not upper case, and has a lower case.
        ("\u{1C5}", "\u{1C6}"),
        ("\u{1F2}", "\u{1F3}"),
        ("a\u{A0}b", "a_b"),
    ] {
        assert_eq!(canonicalize(name), canonical, "{name:?}");
    }
}

#[cfg(test)]
mod canonicalize_invariant_tests {
    use super::*;
    use proptest::prelude::*;

    /// What some step has something to do with, which few names out of all there can be
    /// have. The sigmas are told apart by whether a word ends there.
    const PIECES: &[&str] = &[
        "a", "Z", "_", "0", ".", " ", "\t", "\n", "\r", "\\", "\"", "·", "\u{2024}", "\u{00A0}",
        "Σ", "σ", "ς", "É", "ǅ", "İ",
    ];

    proptest! {
        /// A name that is left as it is is what it would be written as.
        #[test]
        fn a_name_left_alone_is_canonical(
            any in "\\PC{0,100}",
            pieces in proptest::collection::vec(proptest::sample::select(PIECES), 0..24),
        ) {
            for name in [any, pieces.concat()] {
                let canonical = canonicalize(&name);
                prop_assert_eq!(&*canonical, rewritten(name.trim()), "{:?}", name);
            }
        }
    }

    /// The engine's own names are canonical, and nothing is made anew of them.
    #[test]
    fn a_canonical_name_is_borrowed() {
        for name in [
            "population",
            "model\u{00b7}variable",
            "goal_1\u{2024}5_for_temperature",
            "stdlib\u{205a}smth1",
        ] {
            assert!(matches!(canonicalize(name), Cow::Borrowed(_)), "{name:?}");
        }
    }
}

#[test]
fn test_canonical_ident() {
    // Test canonicalization from raw
    let raw = RawIdent::new("Hello World".to_string());
    let canonical = raw.canonicalize();
    assert_eq!(canonical.as_str(), "hello_world");

    // Test direct creation with Ident::new
    let canonical2 = Ident::new("Hello World");
    assert_eq!(canonical.as_str(), canonical2.as_str());

    // Test to_source_repr with Ident::new
    let canonical3 = Ident::new("a.b");
    assert_eq!(canonical3.as_str(), "a·b");
    assert_eq!(canonical3.to_source_repr(), "a.b");

    // Test conversion to String (using Display trait)
    let legacy: String = canonical.to_string();
    assert_eq!(legacy, "hello_world");
}

#[test]
fn test_canonical_ident_with_dots() {
    // Dots OUTSIDE quotes are module-hierarchy separators -> `·`.
    assert_eq!("a·d", &*canonicalize("a.d"));

    // A literal period INSIDE a quoted identifier maps to the reserved
    // sentinel (U+2024), NOT a raw `.` (which would be re-canonicalized
    // into the `·` module separator -- #559). It reverses to `.`
    // via to_source_repr, so user-facing output is byte-unchanged.
    assert_eq!("a\u{2024}d", &*canonicalize("\"a.d\""));
    assert_eq!(Ident::<Canonical>::new("\"a.d\"").to_source_repr(), "a.d");

    // Mixed: unquoted `.` -> `·`, quoted literal `.` -> sentinel.
    assert_eq!("a·b\u{2024}c", &*canonicalize("a.\"b.c\""));
}

#[test]
fn test_ident_join_operation() {
    // Test joining two canonical identifiers
    let module = CanonicalStr::from_canonical_unchecked("model");
    let var = CanonicalStr::from_canonical_unchecked("variable");
    let joined = Ident::<Canonical>::join(&module, &var);
    assert_eq!(joined.as_str(), "model·variable");
    assert_eq!(joined.to_source_repr(), "model.variable");
}

#[test]
fn test_canonical_str_operations() {
    let canonical = Ident::new("module.sub.variable");
    let canonical_str = canonical.as_canonical_str();

    // Test split_at_dot
    if let Some((before, after)) = canonical_str.split_at_dot() {
        assert_eq!(before.as_str(), "module");
        assert_eq!(after.as_str(), "sub·variable");

        // Test nested split on the after part
        if let Some((first, rest)) = after.split_at_dot() {
            assert_eq!(first.as_str(), "sub");
            assert_eq!(rest.as_str(), "variable");
        } else {
            panic!("Expected successful nested split");
        }
    } else {
        panic!("Expected successful split");
    }

    // Test with no dots
    let no_dots = Ident::new("simple");
    assert!(no_dots.as_canonical_str().split_at_dot().is_none());
}

#[test]
fn test_canonical_str_strip_prefix() {
    let ident = Ident::new("stdlib⁚smooth");
    let canonical_str = ident.as_canonical_str();

    if let Some(stripped) = canonical_str.strip_prefix("stdlib⁚") {
        assert_eq!(stripped.as_str(), "smooth");
    } else {
        panic!("Expected successful prefix strip");
    }

    // Test that stripped result maintains canonical form
    let ident2 = Ident::new("model.Sub Module");
    let canonical_str2 = ident2.as_canonical_str();
    if let Some(stripped) = canonical_str2.strip_prefix("model·") {
        assert_eq!(stripped.as_str(), "sub_module");
    } else {
        panic!("Expected successful prefix strip");
    }
}

#[test]
fn test_canonical_str_utility_methods() {
    let ident = Ident::new("model.variable");
    let canonical_str = ident.as_canonical_str();

    // Test starts_with
    assert!(canonical_str.starts_with("model·"));
    assert!(!canonical_str.starts_with("other·"));

    assert_eq!(canonical_str.as_str(), "model·variable");

    // `find` reports BYTE offsets, and the module separator U+00B7 is 2 bytes
    // in UTF-8: it sits at 5, so the variable half starts at 7, not at 6.
    assert_eq!(canonical_str.find("·"), Some(5));
    assert_eq!(canonical_str.find("variable"), Some(7));
    assert_eq!(canonical_str.find("notfound"), None);
}

#[test]
fn test_display_format_edge_cases() {
    // Test empty string
    let empty = canonicalize("");
    assert_eq!(&*empty, "");

    // Test string with only spaces
    let spaces = canonicalize("   ");
    assert_eq!(&*spaces, "");

    // Mixed dots and quotes: unquoted `.` -> `·` (module separator),
    // quoted literal `.` -> the reserved sentinel (#559).
    let complex = canonicalize("a.\"b.c\".d");
    assert_eq!(&*complex, "a·b\u{2024}c·d");
}

#[test]
fn test_unchecked_constructors() {
    // Test unchecked construction of Ident
    let canonical_string = "already_canonical".to_string();
    let ident = Ident::<Canonical>::from_unchecked(canonical_string.clone());
    assert_eq!(ident.as_str(), "already_canonical");

    // Test unchecked construction of CanonicalStr
    let canonical_slice = CanonicalStr::from_canonical_unchecked("canonical·str");
    assert_eq!(canonical_slice.as_str(), "canonical·str");
}

#[test]
fn test_fmt_display_implementations() {
    let ident = Ident::new("Model.Var");
    assert_eq!(format!("{ident}"), "model·var");

    let canonical_str = ident.as_canonical_str();
    assert_eq!(format!("{canonical_str}"), "model·var");
}

/// Tests for the interned storage backing the canonical identifier newtypes
/// (`Ident<Canonical>`, `CanonicalElementName`, `CanonicalDimensionName`).
///
/// The behavioral contract these pin down:
/// - lexicographic `Ord`/`PartialOrd` (determinism of runlists / `BTreeSet`
///   ordering), which must equal sorting the equivalent `&str`s even though
///   the interned handle's natural `Ord` could be pointer-based;
/// - value equality + de-duplication: two values built from strings that
///   canonicalize to the same form are `==`, hash equal, AND share one
///   backing allocation (the whole point of interning);
/// - `Clone` is a cheap handle copy that shares the backing allocation rather
///   than re-allocating a `String`;
/// - HashMap lookups keyed by these types still work both by value and via
///   the `Borrow<str>` path, which requires the manual `Hash` to be value
///   based (consistent with `str`'s `Hash`), not pointer based;
/// - the canonicalization edge cases (idempotency, the `LITERAL_PERIOD_SENTINEL`
///   quoted-period idents) and source round-trip continue to hold.
#[cfg(test)]
mod identifier_tests {
    use super::*;

    /// Each kind of identifier hashes and compares as its string does, so that a map
    /// finds one by the other, and what is sorted by one is sorted by the other.
    #[test]
    fn an_identifier_is_found_and_sorted_as_its_string() {
        fn check<K>(make: impl Fn(&str) -> K)
        where
            K: std::hash::Hash + Ord + AsRef<str> + std::borrow::Borrow<str>,
        {
            use std::hash::BuildHasher;
            let mut map: IdentMap<K, i32> = IdentMap::default();
            map.insert(make("Net Flow"), 42);
            assert_eq!(map.insert(make("net_flow"), 43), Some(42));
            assert_eq!(map.get::<K>(&make("NET FLOW")), Some(&43));
            assert_eq!(map.get::<str>("net_flow"), Some(&43));
            assert_eq!(map.get::<str>("nonexistent"), None);
            let state = IdentBuildHasher::default();
            assert_eq!(state.hash_one(make("Net Flow")), state.hash_one("net_flow"));

            let names = [
                "zebra",
                "model·alpha",
                "café",
                "a_b_c",
                "MODEL·Variable",
                "Apple",
            ];
            let mut all: Vec<K> = names.iter().map(|name| make(name)).collect();
            all.sort();
            assert!(all.is_sorted_by_key(|name| name.as_ref().to_string()));
        }
        check(Ident::<Canonical>::new);
        check(CanonicalElementName::from_raw);
        check(CanonicalDimensionName::from_raw);
    }

    /// With debug assertions on, each map draws its own random key, so two
    /// maps holding the same keys iterate in different orders: what the tests need in
    /// order to see an order that reached what a person is given. 64 keys leave two
    /// independent random orders equal with probability 1/64!.
    #[test]
    fn ident_map_order_is_random_per_map_exactly_under_debug_assertions() {
        let order = || {
            let map: IdentMap<Ident<Canonical>, ()> = (0..64)
                .map(|i| (Ident::new(&format!("order_probe_{i}")), ()))
                .collect();
            map.keys().cloned().collect::<Vec<_>>()
        };
        assert_eq!(order() != order(), cfg!(debug_assertions));
    }

    /// A name goes through its canonical form as it is, and comes back with its periods.
    #[test]
    fn a_name_is_the_same_canonical_and_as_it_is_written() {
        for (raw, canonical, source) in [
            (
                "model.sub.variable",
                "model·sub·variable",
                "model.sub.variable",
            ),
            ("\"a.b\"", "a\u{2024}b", "a.b"),
            ("Hello World", "hello_world", "hello_world"),
        ] {
            let ident = Ident::new(raw);
            assert_eq!(ident.as_str(), canonical);
            assert_eq!(ident, Ident::new(canonical));
            assert_eq!(ident, Ident::from_str_unchecked(canonical));
            assert_eq!(ident.to_source_repr(), source);
        }
    }
}

// Implementations for identifier types

impl RawIdent {
    /// Create a new raw identifier
    pub fn new(s: String) -> Self {
        RawIdent(s)
    }

    /// Create from a string slice
    pub fn new_from_str(s: &str) -> Self {
        RawIdent(s.to_string())
    }

    /// Canonicalize this identifier (returns new type)
    pub fn canonicalize(&self) -> Ident<Canonical> {
        Ident::new(&self.0)
    }

    /// Get the underlying raw string
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl CanonicalDimensionName {
    /// Create from a raw string, canonicalizing it
    pub fn from_raw(s: &str) -> Self {
        CanonicalDimensionName(canonicalize(s).into())
    }

    /// Get the underlying canonical string
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl CanonicalElementName {
    /// Create from a raw string, canonicalizing it
    pub fn from_raw(s: &str) -> Self {
        CanonicalElementName(canonicalize(s).into())
    }

    /// The key of a per-element equation's subscript -- `nyc`, `nyc,young`,
    /// `"a1,b1"` -- as one comma-joined string of canonical element names:
    /// the subscript is split on the commas outside double quotes, each part
    /// trimmed and canonicalized, and the parts joined with `,`.
    ///
    /// This is the one place that says what a subscript names, and every key of an
    /// element goes through it, so `nyc, young`, `NYC,Young` and `nyc,young` are one
    /// element. Never make a key by canonicalizing the whole subscript: the space after
    /// a comma becomes an underscore (`nyc,_young`), which is no element's, and the
    /// equation is left out without a word. A quoted whole subscript (`"a1,b1"`) is one
    /// part whose quotes go, so it is the same element of two dimensions as `a1,b1`; a
    /// comma inside quotes is part of an element's name.
    ///
    /// The key is the parts joined with `,` and without their quotes, so an
    /// element whose NAME contains a comma is told from the combination of
    /// its pieces only by the dimensions it is an element of
    /// ([`Self::readings`]): `"ny,c"` on a one-dimensional variable keys as
    /// `ny,c`, the same key the pair (`ny`, `c`) has on a two-dimensional
    /// one.
    pub fn from_subscript(subscript: &str) -> Self {
        let mut parts: Vec<String> = Vec::new();
        let mut current = String::new();
        let mut in_quotes = false;
        for ch in subscript.chars() {
            match ch {
                '"' => {
                    in_quotes = !in_quotes;
                    current.push(ch);
                }
                ',' if !in_quotes => parts.push(std::mem::take(&mut current)),
                _ => current.push(ch),
            }
        }
        parts.push(current);
        Self::from_parts(&parts)
    }

    /// The same key as [`Self::from_subscript`], from a subscript already
    /// split into its parts, one element name per dimension.
    /// Each part is trimmed and canonicalized, and the parts joined with `,`.
    pub fn from_parts<S: AsRef<str>>(parts: &[S]) -> Self {
        let key = parts
            .iter()
            .map(|part| canonicalize(part.as_ref().trim()))
            .collect::<Vec<_>>()
            .join(",");
        CanonicalElementName(key.into())
    }

    /// The key's parts, one canonical element name per dimension: the
    /// inverse of [`Self::from_parts`] where no name has a comma in it.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.as_str().split(',')
    }

    /// The elements of `dims` dimensions the key can be, each as its
    /// canonical name on every one of them, where `is_element` says whether a
    /// dimension has an element of a name. More than one is where names with
    /// commas in them make two elements one key (`a,b` and `c`, or `a` and
    /// `b,c`): no more than two are given, since either is a guess.
    pub fn readings(
        &self,
        dims: usize,
        is_element: impl Fn(usize, &str) -> bool,
    ) -> Vec<Vec<String>> {
        let pieces: Vec<&str> = self.parts().collect();
        // By how many pieces are used up, what those are on the dimensions so
        // far.
        let mut found: Vec<Vec<Vec<String>>> = vec![Vec::new(); pieces.len() + 1];
        found[0].push(Vec::new());
        for dim in 0..dims {
            let mut next = vec![Vec::new(); pieces.len() + 1];
            for to in 1..=pieces.len() {
                for from in (0..to).filter(|&from| !found[from].is_empty()) {
                    let name = pieces[from..to].join(",");
                    if is_element(dim, &name) {
                        next[to].extend(found[from].iter().map(|so_far| {
                            let mut names = so_far.clone();
                            names.push(name.clone());
                            names
                        }));
                        next[to].truncate(2);
                    }
                }
            }
            found = next;
        }
        found.pop().unwrap_or_default()
    }

    /// Get the underlying canonical string
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// Display implementations for better debugging

impl fmt::Display for RawIdent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Display for CanonicalDimensionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for CanonicalElementName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<CanonicalDimensionName> for DimensionName {
    fn from(canonical: CanonicalDimensionName) -> Self {
        canonical.0.to_string()
    }
}

impl From<CanonicalElementName> for ElementName {
    fn from(canonical: CanonicalElementName) -> Self {
        canonical.0.to_string()
    }
}

// AsRef implementations for convenient use in APIs

impl AsRef<str> for RawIdent {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for CanonicalDimensionName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for CanonicalElementName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Marker type for canonical identifiers
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Canonical;

/// An identifier in canonical form ([`canonicalize`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ident<State = Canonical> {
    inner: Arc<str>,
    _phantom: PhantomData<State>,
}

/// A borrowed canonical string slice wrapper
/// This type guarantees the string is in canonical form
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct CanonicalStr<'a> {
    inner: &'a str,
}

impl<'a> CanonicalStr<'a> {
    /// Create a CanonicalStr from a string known to be canonical
    ///
    /// Note: Caller must guarantee that the string is already in canonical form
    pub fn from_canonical_unchecked(s: &'a str) -> Self {
        CanonicalStr { inner: s }
    }

    /// Get the underlying string slice
    pub fn as_str(&self) -> &str {
        self.inner
    }

    /// Convert canonical identifier to source code representation.
    ///
    /// Replaces middle dots (·) used internally for module hierarchy separators
    /// back to periods (.) for display in source code or user-facing output.
    pub fn to_source_repr(&self) -> Cow<'_, str> {
        canonical_to_source(self.inner)
    }

    /// Find and split at the first middle dot, maintaining canonical guarantee
    pub fn split_at_dot(&self) -> Option<(CanonicalStr<'a>, CanonicalStr<'a>)> {
        self.inner.find('·').map(|pos| {
            let before = CanonicalStr::from_canonical_unchecked(&self.inner[..pos]);
            let after = CanonicalStr::from_canonical_unchecked(&self.inner[pos + '·'.len_utf8()..]);
            (before, after)
        })
    }

    /// Strip a prefix if present, maintaining canonical guarantee
    pub fn strip_prefix(&self, prefix: &str) -> Option<CanonicalStr<'a>> {
        self.inner
            .strip_prefix(prefix)
            .map(CanonicalStr::from_canonical_unchecked)
    }

    /// Check if this identifier starts with a given prefix
    pub fn starts_with(&self, prefix: &str) -> bool {
        self.inner.starts_with(prefix)
    }

    /// Find the position of a substring
    pub fn find(&self, pat: &str) -> Option<usize> {
        self.inner.find(pat)
    }
}

impl Ident<Canonical> {
    /// Create a canonical identifier from a raw string.
    ///
    /// This is the primary constructor: it canonicalizes the input and wraps
    /// the result in an owned `Ident`. Internally uses `canonicalize()` which
    /// avoids allocation when the input is already canonical.
    pub fn new(s: &str) -> Self {
        Ident {
            inner: canonicalize(s).into(),
            _phantom: PhantomData,
        }
    }

    /// Create from an already-canonicalized string
    ///
    /// Note: Caller must guarantee the string is already canonical
    pub fn from_unchecked(s: String) -> Self {
        Ident {
            inner: s.into(),
            _phantom: PhantomData,
        }
    }

    /// Create from an already-canonicalized string slice
    ///
    /// Note: Caller must guarantee the string is already canonical
    pub fn from_str_unchecked(s: &str) -> Self {
        Ident {
            inner: s.into(),
            _phantom: PhantomData,
        }
    }

    /// Get as a CanonicalStr
    pub fn as_canonical_str(&self) -> CanonicalStr<'_> {
        CanonicalStr::from_canonical_unchecked(&self.inner)
    }

    /// Join two canonical identifiers with a middle dot separator
    pub fn join(module: &CanonicalStr, var: &CanonicalStr) -> Self {
        Ident {
            inner: format!("{}·{}", module.as_str(), var.as_str()).into(),
            _phantom: PhantomData,
        }
    }

    /// Get the underlying canonical string
    pub fn as_str(&self) -> &str {
        &self.inner
    }

    /// Consume self and return the underlying String
    pub fn into_string(self) -> String {
        self.inner.to_string()
    }

    /// Convert canonical identifier to source code representation.
    ///
    /// Replaces middle dots (·) used internally for module hierarchy separators
    /// back to periods (.) for display in source code or user-facing output.
    ///
    /// For example:
    /// - Internal canonical: "model·variable"
    /// - Source representation: "model.variable"
    ///
    /// This is the inverse of the canonicalization process that converts
    /// periods to middle dots to distinguish module separators from literal
    /// periods in quoted identifiers.
    pub fn to_source_repr(&self) -> String {
        canonical_to_source(&self.inner).into_owned()
    }
}

// Implement AsRef for convenient usage
impl AsRef<str> for Ident<Canonical> {
    fn as_ref(&self) -> &str {
        &self.inner
    }
}

// An identifier hashes as its string, which `Borrow` promises.
impl std::borrow::Borrow<str> for Ident<Canonical> {
    fn borrow(&self) -> &str {
        &self.inner
    }
}

// One canonical name as another kind of one.
impl From<&Ident<Canonical>> for CanonicalDimensionName {
    fn from(ident: &Ident<Canonical>) -> Self {
        CanonicalDimensionName(ident.inner.clone())
    }
}

impl From<&Ident<Canonical>> for CanonicalElementName {
    fn from(ident: &Ident<Canonical>) -> Self {
        CanonicalElementName(ident.inner.clone())
    }
}

impl From<&CanonicalDimensionName> for CanonicalElementName {
    fn from(name: &CanonicalDimensionName) -> Self {
        CanonicalElementName(name.0.clone())
    }
}

impl std::borrow::Borrow<str> for CanonicalDimensionName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for CanonicalElementName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl<'a> AsRef<str> for CanonicalStr<'a> {
    fn as_ref(&self) -> &str {
        self.inner
    }
}

// Display implementations
impl fmt::Display for Ident<Canonical> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.inner)
    }
}

impl<'a> fmt::Display for CanonicalStr<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

// ===== Helper Functions for Regex-Free Parsing =====

/// Replace whitespace sequences with underscores.
/// Handles: literal `\n` and `\r` (two-character sequences), actual newlines/carriage returns,
/// tabs, spaces, and non-breaking spaces (U+00A0). Consecutive matches become a single underscore.
pub fn replace_whitespace_with_underscore(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut in_whitespace = false;

    while let Some(c) = chars.next() {
        // Check for escaped sequences: literal \n or \r (two characters)
        if c == '\\'
            && let Some(&next) = chars.peek()
            && (next == 'n' || next == 'r')
        {
            chars.next(); // consume the 'n' or 'r'
            if !in_whitespace {
                result.push('_');
                in_whitespace = true;
            }
            continue;
        } else if c == '\\' {
            // Not an escape sequence we handle, pass through
            in_whitespace = false;
            result.push(c);
        } else if c == '\n' || c == '\r' || c == '\t' || c == ' ' || c == '\u{00A0}' {
            // Actual whitespace characters
            if !in_whitespace {
                result.push('_');
                in_whitespace = true;
            }
        } else {
            in_whitespace = false;
            result.push(c);
        }
    }

    result
}

/// Iterator over identifier parts (quoted and unquoted sections).
/// Handles quoted strings with escaped quotes inside them.
/// Matches the regex: [^"]+|"((\\")|[^"])*"
struct IdentifierPartIterator<'a> {
    remaining: &'a str,
}

impl<'a> IdentifierPartIterator<'a> {
    fn new(s: &'a str) -> Self {
        IdentifierPartIterator { remaining: s }
    }
}

impl<'a> Iterator for IdentifierPartIterator<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining.is_empty() {
            return None;
        }

        let bytes = self.remaining.as_bytes();

        if bytes[0] == b'"' {
            // Quoted section: find the closing quote, handling escaped quotes
            let mut i = 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    // Skip escaped quote
                    i += 2;
                } else if bytes[i] == b'"' {
                    // Found closing quote
                    let part = &self.remaining[..i + 1];
                    self.remaining = &self.remaining[i + 1..];
                    return Some(part);
                } else {
                    i += 1;
                }
            }
            // Unclosed quote - return rest as is
            let part = self.remaining;
            self.remaining = "";
            Some(part)
        } else {
            // Unquoted section: find the next quote or end
            let end = self.remaining.find('"').unwrap_or(self.remaining.len());
            let part = &self.remaining[..end];
            self.remaining = &self.remaining[end..];
            if part.is_empty() {
                self.next()
            } else {
                Some(part)
            }
        }
    }
}

#[cfg(test)]
mod whitespace_replacement_tests {
    use super::*;

    #[test]
    fn test_replace_actual_newline() {
        assert_eq!(replace_whitespace_with_underscore("a\nb"), "a_b");
    }

    #[test]
    fn test_replace_actual_carriage_return() {
        assert_eq!(replace_whitespace_with_underscore("a\rb"), "a_b");
    }

    #[test]
    fn test_replace_crlf() {
        assert_eq!(replace_whitespace_with_underscore("a\r\nb"), "a_b");
    }

    #[test]
    fn test_replace_escaped_newline() {
        // Literal backslash-n in the string (two characters: '\' and 'n')
        assert_eq!(replace_whitespace_with_underscore("a\\nb"), "a_b");
    }

    #[test]
    fn test_replace_escaped_carriage_return() {
        // Literal backslash-r in the string (two characters: '\' and 'r')
        assert_eq!(replace_whitespace_with_underscore("a\\rb"), "a_b");
    }

    #[test]
    fn test_replace_space() {
        assert_eq!(
            replace_whitespace_with_underscore("hello world"),
            "hello_world"
        );
    }

    #[test]
    fn test_replace_non_breaking_space() {
        // U+00A0 non-breaking space
        assert_eq!(replace_whitespace_with_underscore("a\u{00A0}b"), "a_b");
    }

    #[test]
    fn test_replace_tab() {
        assert_eq!(replace_whitespace_with_underscore("a\tb"), "a_b");
        // Tabs collapse with other whitespace
        assert_eq!(replace_whitespace_with_underscore("a\t \nb"), "a_b");
    }

    #[test]
    fn test_consecutive_whitespace_collapsed() {
        // Multiple spaces should become single underscore
        assert_eq!(replace_whitespace_with_underscore("a   b"), "a_b");
        // Mixed whitespace types should collapse
        assert_eq!(replace_whitespace_with_underscore("a \n \r b"), "a_b");
    }

    #[test]
    fn test_leading_trailing_whitespace() {
        assert_eq!(replace_whitespace_with_underscore(" a b "), "_a_b_");
    }

    #[test]
    fn test_empty_string() {
        assert_eq!(replace_whitespace_with_underscore(""), "");
    }

    #[test]
    fn test_no_whitespace() {
        assert_eq!(replace_whitespace_with_underscore("hello"), "hello");
    }

    #[test]
    fn test_unicode_preserved() {
        assert_eq!(replace_whitespace_with_underscore("Å b"), "Å_b");
    }

    #[test]
    fn test_multiple_segments() {
        assert_eq!(replace_whitespace_with_underscore("a b c d"), "a_b_c_d");
    }
}

#[cfg(test)]
mod element_subscript_key_tests {
    //! `CanonicalElementName::from_subscript` is the one owner of what a
    //! per-element subscript names, so every spelling a reader or an API
    //! caller can produce for one element combination must key the same
    //! string as the combination's canonical comma-joined element names.

    use super::CanonicalElementName;
    use proptest::prelude::*;

    /// A canonical element name as the dimension declares it.
    fn element_name() -> impl Strategy<Value = String> {
        "[a-z][a-z0-9_]{0,7}".prop_map(|s| s.to_string())
    }

    /// Spell one canonical element name the way a modeller or a tool might:
    /// optional spaces on either side, and an upper-cased first letter.
    fn spelling(name: &str, pad_left: usize, pad_right: usize, upper: bool) -> String {
        let mut spelled = String::new();
        spelled.push_str(&" ".repeat(pad_left));
        if upper {
            let mut chars = name.chars();
            if let Some(first) = chars.next() {
                spelled.extend(first.to_uppercase());
                spelled.push_str(chars.as_str());
            }
        } else {
            spelled.push_str(name);
        }
        spelled.push_str(&" ".repeat(pad_right));
        spelled
    }

    proptest! {
        /// Any spacing and capitalization of a one-, two- or three-dimensional
        /// combination keys the same string as the canonical join -- and the
        /// canonical join is a fixed point of the owner.
        #[test]
        fn every_spelling_of_a_combination_keys_the_canonical_join(
            names in prop::collection::vec(element_name(), 1..=3),
            pads in prop::collection::vec((0usize..=2, 0usize..=2, any::<bool>()), 3),
        ) {
            let canonical = names.join(",");
            let spelled: Vec<String> = names
                .iter()
                .zip(pads.iter())
                .map(|(name, &(l, r, upper))| spelling(name, l, r, upper))
                .collect::<Vec<_>>();
            let spelled = spelled.join(",");
            let key = CanonicalElementName::from_subscript(&spelled);
            prop_assert_eq!(key.as_str(), canonical.as_str(), "spelling {:?}", spelled);
            let fixed_point = CanonicalElementName::from_subscript(&canonical);
            prop_assert_eq!(fixed_point.as_str(), canonical.as_str());
        }
    }

    /// A quoted whole subscript is one part whose quotes canonicalization
    /// strips, so it keys the two-dimensional combination `a1,b1`; a comma
    /// inside quotes stays part of the element name.
    #[test]
    fn quotes_keep_a_comma_inside_an_element_name() {
        assert_eq!(
            CanonicalElementName::from_subscript("\"a1,b1\"").as_str(),
            "a1,b1"
        );
        assert_eq!(
            CanonicalElementName::from_subscript("\"a,b\", c").as_str(),
            "a,b,c"
        );
    }

    /// Whole-string canonicalization is the key no combination ever equals:
    /// the space after the comma becomes an underscore.  Pinned so the owner
    /// is never replaced by it.
    #[test]
    fn whole_string_canonicalization_is_not_the_key() {
        assert_eq!(
            CanonicalElementName::from_subscript("nyc, young").as_str(),
            "nyc,young"
        );
        assert_ne!(
            CanonicalElementName::from_raw("nyc, young").as_str(),
            "nyc,young"
        );
    }

    #[test]
    fn a_key_is_read_by_the_names_its_dimensions_have() {
        type Row<'a> = (&'a str, &'a [&'a [&'a str]], &'a [&'a [&'a str]]);
        let two: &[&[&str]] = &[&["a,b", "a"], &["c", "b,c"]];
        let rows: &[Row] = &[
            ("NYC, Young", &[&["nyc"], &["young"]], &[&["nyc", "young"]]),
            ("NYC, Young", &[&["nyc"], &["old"]], &[]),
            ("nyc", &[&["nyc"], &["young"]], &[]),
            ("nyc,young", &[&["nyc"]], &[]),
            ("nyc", &[], &[]),
            // A comma in a name, in the first, the last and both.
            ("\"A, b\"", &[&["a,_b", "c"]], &[&["a,_b"]]),
            ("a,_b,c", &[&["a,_b"], &["c"]], &[&["a,_b", "c"]]),
            ("c,a,_b", &[&["c"], &["a,_b"]], &[&["c", "a,_b"]]),
            ("a,b,c,d", &[&["a,b"], &["c,d"]], &[&["a,b", "c,d"]]),
            // Two elements with one key.
            ("a,b,c", two, &[&["a", "b,c"], &["a,b", "c"]]),
            ("a,c", two, &[&["a", "c"]]),
        ];
        for (key, dims, want) in rows {
            let got = CanonicalElementName::from_subscript(key)
                .readings(dims.len(), |dim, name| dims[dim].contains(&name));
            assert_eq!(&got, want, "{key} of {dims:?}");
        }
    }
}

#[cfg(test)]
mod identifier_part_iterator_tests {
    use super::*;

    #[test]
    fn test_simple_unquoted() {
        let parts: Vec<_> = IdentifierPartIterator::new("abc").collect();
        assert_eq!(parts, vec!["abc"]);
    }

    #[test]
    fn test_simple_quoted() {
        let parts: Vec<_> = IdentifierPartIterator::new("\"abc\"").collect();
        assert_eq!(parts, vec!["\"abc\""]);
    }

    #[test]
    fn test_mixed_unquoted_quoted() {
        // a."b c" should yield "a." and "\"b c\""
        let parts: Vec<_> = IdentifierPartIterator::new("a.\"b c\"").collect();
        assert_eq!(parts, vec!["a.", "\"b c\""]);
    }

    #[test]
    fn test_multiple_quoted_sections() {
        // "a/d"."b c" should yield "\"a/d\"", ".", "\"b c\""
        let parts: Vec<_> = IdentifierPartIterator::new("\"a/d\".\"b c\"").collect();
        assert_eq!(parts, vec!["\"a/d\"", ".", "\"b c\""]);
    }

    #[test]
    fn test_escaped_quote_inside_quoted() {
        // "b \"c\"" should be a single part with escaped quotes
        let parts: Vec<_> = IdentifierPartIterator::new("\"b \\\"c\\\"\"").collect();
        assert_eq!(parts, vec!["\"b \\\"c\\\"\""]);
    }

    #[test]
    fn test_complex_mixed() {
        // "a/d"."b \"c\"" should yield parts correctly
        let parts: Vec<_> = IdentifierPartIterator::new("\"a/d\".\"b \\\"c\\\"\"").collect();
        assert_eq!(parts, vec!["\"a/d\"", ".", "\"b \\\"c\\\"\""]);
    }

    #[test]
    fn test_empty_string() {
        let parts: Vec<_> = IdentifierPartIterator::new("").collect();
        assert!(parts.is_empty());
    }

    #[test]
    fn test_only_dots() {
        let parts: Vec<_> = IdentifierPartIterator::new("...").collect();
        assert_eq!(parts, vec!["..."]);
    }

    #[test]
    fn test_unquoted_with_dots() {
        let parts: Vec<_> = IdentifierPartIterator::new("a.b.c").collect();
        assert_eq!(parts, vec!["a.b.c"]);
    }
}

// ===== Engine-specific additions =====

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum UnitError {
    /// A syntax error in a `<units>` string. The reason rides on the
    /// `EquationError` itself, like every other error this crate raises --
    /// `ConsistencyError` carries its own only because it has no `EquationError`
    /// to put it on.
    DefinitionError(EquationError),
    /// A dimensional inconsistency: its code, the span it was found at, the
    /// reason, and the element of an arrayed variable whose own equation the
    /// span indexes (its canonical key), `None` for an equation every element
    /// follows.
    ConsistencyError(ErrorCode, Loc, Option<String>, Option<String>),
}

impl fmt::Display for UnitError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            UnitError::DefinitionError(err) => write!(f, "unit definition:{err}"),
            UnitError::ConsistencyError(err, loc, details, _) => {
                if let Some(details) = details {
                    write!(f, "unit consistency:{loc}:{err} -- {details}")
                } else {
                    write!(f, "unit consistency:{loc}:{err}")
                }
            }
        }
    }
}

// Macros for error creation

#[macro_export]
macro_rules! eprintln(
    ($($arg:tt)*) => {{
        use std::io::Write;
        let r = writeln!(&mut ::std::io::stderr(), $($arg)*);
        r.expect("failed printing to stderr");
    }}
);

/// `Err` of an `EquationError` at `start..end`. The four-argument form carries
/// the reason the raising site had in hand; the three-argument form is for a
/// failure the code and the span already describe (see `EquationError::details`).
#[macro_export]
macro_rules! eqn_err(
    ($code:tt, $start:expr, $end:expr) => {{
        use $crate::common::{EquationError, ErrorCode};
        Err(EquationError::new(ErrorCode::$code, $start, $end))
    }};
    ($code:tt, $start:expr, $end:expr, $details:expr) => {{
        use $crate::common::{EquationError, ErrorCode};
        Err(EquationError::detailed(ErrorCode::$code, $start, $end, $details))
    }};
);

#[macro_export]
macro_rules! model_err(
    ($code:tt, $str:expr) => {{
        use $crate::common::{Error, ErrorCode, ErrorKind};
        Err(Error::new(
            ErrorKind::Model,
            ErrorCode::$code,
            Some($str),
        ))
    }}
);

#[macro_export]
macro_rules! sim_err {
    ($code:tt, $str:expr) => {{
        use $crate::common::{Error, ErrorCode, ErrorKind};
        Err(Error::new(
            ErrorKind::Simulation,
            ErrorCode::$code,
            Some($str),
        ))
    }};
    ($code:tt) => {{
        use $crate::common::{Error, ErrorCode, ErrorKind};
        Err(Error::new(ErrorKind::Simulation, ErrorCode::$code, None))
    }};
}

/// An error displays as the reason a user reads -- the raising site's, else
/// what the code means -- with no code name or kind wrapped around it, so an
/// error quoted into another's message reads as one sentence rather than
/// nesting `Kind{code: ...}` wrappers.
#[test]
fn an_error_displays_as_its_reason() {
    let bare = Error::new(ErrorKind::Model, ErrorCode::CircularDependency, None);
    assert_eq!(
        bare.to_string(),
        "the equations depend on each other in a cycle"
    );
    assert_eq!(bare.reason(), ErrorCode::CircularDependency.description());

    let inner = Error::new(
        ErrorKind::Import,
        ErrorCode::Generic,
        Some("cannot resolve data file 'missing.csv'".to_string()),
    );
    let outer = Error::new(
        ErrorKind::Import,
        ErrorCode::Generic,
        Some(format!("Failed to parse MDL: {inner}")),
    );
    assert_eq!(
        outer.to_string(),
        "Failed to parse MDL: cannot resolve data file 'missing.csv'"
    );
    // The code's name is `ErrorCode`'s `Display`, kept for summaries.
    assert_eq!(bare.code.to_string(), "circular_dependency");
}
