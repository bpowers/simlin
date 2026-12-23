# simlin-base

What every simlin crate is built on: the data model and the patches to it, identifiers, errors, dimensions, equations as text (the grammar, the printers and one canonical form), the builtin functions, the standard library of module functions, and the results of a run.
It uses no other simlin crate.
The root `CLAUDE.md` holds the development rules; this file is a map of where functionality lives (paths are relative to this crate's `src/`) and of the standing invariants code in this crate keeps.
A run is made by [simlin-compiler](/src/simlin-compiler/CLAUDE.md), which reads equations by the grammar here and dimensions by the rules here.
So what a file or an edit makes of an equation is what runs: never add a second reader of either.

## Data model and identifiers

- `datamodel.rs` -- the canonical serializable model: `Project`, `Model` (with optional `MacroSpec`), `Variable`, `Equation` (`Scalar`, `ApplyToAll`, `Arrayed` with an EXCEPT default), `Dimension` with `mappings`, views.
  `Project::default_model` is the one statement of the model a host runs when it names none: the model whose name is `main` (`canonical_model_name`, so `Main` and an unnamed model are it), else the first that is neither a macro nor a stdlib model.
  `Model.variables` and `StockFlow.elements` are `SharedVec`s, each element behind its own `Arc`, so a clone of a project (a host's undo copy) shares every variable and view element until one is edited.
  A `SharedVec` has no `iter_mut`, `IndexMut` or `&mut` iteration, so every mutation says what it touches and nothing unshares by accident: `get_mut`, `find_mut` and `replace` for one element, `edit_where` for the ones a predicate picks, `update` for a pass that can't tell beforehand what it changes (it reads each element and returns a replacement for the ones it changes, so it cannot change one and leave it out), and `rewrite` for a pass over a plain `Vec` that changes them all (imports, layout generation).
  No mutation's result depends on whether a copy shares the elements; `patch_sharing_tests.rs` holds every patch operation to that, and to leaving each variable and view element it does not change in the allocation it was in (two models in the default suite, and the corpus in the gates).
  - `==` on the datamodel is "the same model", bit for bit: every float-bearing type compares its floats by their bits (`bitwise_eq!`, which destructures without `..` and refuses an unmarked float; `LinkShape` and `Dt` by hand), so every datamodel type is `Eq`, a value holding a NaN equals itself, and `0.0` is not `-0.0`.
    `SharedVec::share_identical` relies on it to put an old allocation back for an equal element of a view built afresh.
  - `Variable::expression_texts` (with `expression_texts_mut` and `map_expression_texts`, all three from one walk) is the one statement of where a variable holds text the engine parses as an expression: the equation's texts, an element's initial, `ACTIVE INITIAL`, and the conveyor and leak options (`ExpressionRole::Option`, one `StockOption` each, `StockOption::ALL`; `Compat::expression_texts` is the options' share).
    A pass over what a variable references (a rename, `model_reads`) takes the texts from it.
  - `Model::map_variable_names` (over `Variable::names` and `ViewElement::names`, each from one walk) is the one statement of where a model holds a variable's name outside an expression, each under its `NameRole`: a variable's own name, a stock's flow lists, a module reference's ends, a spread inflow's distribution (a variable's name or a list of numbers, never an expression), a group's members, a macro's parameters and outputs, and a diagram element's label; a loop names its variables by uid.
    Both walks destructure without `..`, so a field added to a model, a variable or a view element fails to compile until it is listed as an expression, a name or neither.
  - A stock's `inflows`/`outflows` hold what the producer wrote, a repeat included; `distinct_stock_flows` is the one statement of how they are read (each flow once, at its first occurrence -- the engine's rule, unverified against Stella and Vensim).
    The layout metadata, the MDL writer's `INTEG` and the patch ops, which store the set, take it through that, and simlin-compiler reads a list the same way.
    The order of a list is the modeler's and every patch operation keeps it: XMILE 1.0 section 4.2 makes it the inflows' priority and a queue's outflow priority, and conveyors read it (`patch_flow_order_tests.rs`).
- `common.rs` -- `ErrorCode`, `Error`, `EquationError`, `Result`; the identifier types.
  An `EquationError` is `{start, end, code, details}`: the code names the CLASS of failure, the span points at the offending text (which simlin-engine's `errors.rs` renders as a source snippet), and `details` carries the reason when it is not visible in the span -- the name that did not resolve, the arity a call missed, the reference whose dimensions did not fit.
  A parse error's `details` are what the grammar says is wrong (`parse::ParseError`), and its span what it says it of.
  An `Error`'s `details` is likewise a complete phrase ("there is no model named 'x'", never a bare "x"), and an `Error` displays as `Error::reason`: its `details`, else `ErrorCode::description`, the plain-words meaning every code has.
  `ErrorCode`'s own `Display` is its snake_case name, for the terminal summaries.
  - `canonicalize` lowercases and normalizes a raw name; `Ident<Canonical>`, `CanonicalDimensionName`, and `CanonicalElementName` hold one, and a clone of any shares its text.
    They hash as their string does, which is what lets a map keyed by one be probed with a `&str`.
    A map keyed by one, by a reference to one, or by a key made of them is `common::IdentMap`, never `HashMap`; `scripts/lint-project.sh` refuses the other spellings.
    Sub-model variables are addressed as `module·var` (U+00B7).
  - `CanonicalElementName::from_subscript` / `from_parts` is the one place that says what a per-element subscript names (split on commas outside quotes, each part canonicalized, joined with `,`), and every key of an element goes through it.
    Never key one side by canonicalizing the whole subscript.
    `readings` says which elements of some dimensions a key can be, which its pieces alone do not where a name has a comma in it.
- `results.rs` -- `Results` (offsets plus step-major series; `step_count` is the rows a run saved, each a step it evaluated) and `Specs`, the step grid as files and hosts read it: which steps a run takes, the time of each, and which of them it saves.
  `Results::print_tsv` prints one column per key of the results-offset map, in slot order; a slot the map has no key for is not printed.

## Equations as text

- `parse.rs` is the one grammar: text to an `Ast`, in one pass, with the names kept as the caller has it (`Keep`): `Names`, the symbols of `names.rs`, for simlin-compiler, which parses every equation of a project into one `Ast`, and `AsWritten` for an `Expr0`.
  `Tokens` is its tokens, for what asks less of a text than a tree.
  How deep an equation may be is `DEEPEST`, and `ast::TALLEST` how long a chain of operators may be in an `Expr0`, whose readers all follow it on the stack.
- `ast::Expr0` is an equation as a tree that can be changed and printed; `Expr0::new` makes it from the grammar's.
- `ast::needs_quoting` is the one statement of which names cannot be written bare when an identifier is printed back to equation text: a keyword (`parse::is_keyword`) and a zero-argument builtin's name (`Function::is_bare`), besides a text that is not one word (`parse::is_word`).
  Bare is the builtin and quoted is the variable that the model has, so a variable declared under a builtin's name (Vensim models declare `dt = TIME STEP`) round-trips quoted.
  The rule is Simlin's own, beyond XMILE 1.0, which reserves function names; the MDL reader quotes a reference to a variable the model declares under such a name, and the MDL writer writes the builtin as Vensim's keyword and the variable as its name (`src/simlin-formats/src/mdl/CLAUDE.md`).
  `ast::print_eqn_proptest` holds `parse(print_eqn(e)) == e` over every `Expr0` variant, index form and name class (`ast::expr0_strategy`).
- `ast::CanonicalEqn` (built by `Expr0::canonical`) is the one normal form of an equation: no source positions, canonical idents and function names, numbers by value, and one spelling of what has several.
  The save check compares equations by it, and a caller with a further notion of sameness layers it over this form rather than restating it.
- `ast::equation_to_latex` is an equation as the editor shows it.
- `function.rs` has the builtin functions: the names of each, how many arguments it has, and how it takes them.
  What a call comes to is simlin-compiler's.

## Dimensions

`dimensions.rs` says how the dimensions of a project go together: which dimension of an equation each of a variable's goes with where it is read without subscripts (`Dims::pair`), and which element a subscript reads across a mapping (`Dims::read_one`).
simlin-compiler runs a model by these rules, and what reads and writes files asks them by names as text (`DimensionsContext`).
Vensim's rule is that a mapping is consulted for a subscript on the right of an equation and not on its left.
Subscripts are 1-based in source and 0-based internally.

## Invariants

- **Floats.** `float::NA` is Vensim's `:NA:`, the finite value `-2^109`, so `IF x = :NA:` works and `:NA:` arithmetic stays finite.
  A NaN says that something is wrong, and spreads through arithmetic and not through conditions.
  The module docs of `float.rs` are the landing page for this.

## Generated files

Do not edit: `src/stdlib.gen.rs` is generated from the repo-root `stdlib/*.stmx` (`pnpm rebuild-stdlib`) and carries a hash that a test checks.

The `test-support` feature compiles in the test helpers other crates' tests use; it is for `[dev-dependencies]` edges alone.
