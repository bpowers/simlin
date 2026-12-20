# simlin-engine

What every host compiles, checks and runs a model with: it gives [simlin-compiler](/src/simlin-compiler/CLAUDE.md) a project of the data model and puts what comes back into the product's own words.
All the work on equations is in that crate; what is here is what a person calls things, what is said of a project as a document, and which loops are listed as one.
The root `CLAUDE.md` holds the development rules; this file is a map of where functionality lives (paths are relative to this crate's `src/`) and of the standing invariants code in this crate keeps.
It is built on [simlin-base](/src/simlin-base/CLAUDE.md), which has the data model, identifiers, errors and results.
The file formats ([simlin-formats](/src/simlin-formats/CLAUDE.md)) and the edits to a project ([simlin-edit](/src/simlin-edit/CLAUDE.md)) do not depend on it, and its unit tests use both.
The diagram layout ([simlin-layout](/src/simlin-layout/CLAUDE.md)), the [save check](/src/simlin-save-check/CLAUDE.md) and the [agent tools](/src/simlin-tools/CLAUDE.md) are built on it.

Design references:

- [Engine performance](/docs/design/engine-performance.md) -- the measured profile and how to measure a change
- [Loops That Matter](/docs/reference/ltm--loops-that-matter.md) -- the method that loops are scored by
- [Conveyors](/docs/design/conveyors.md) and [queues](/docs/design/queues.md) -- what each does, and where that is from
- [XMILE v1.0](/docs/reference/xmile-v1.0.html) -- the interchange spec; grep it before claiming what it says
- [Rust standards](/docs/dev/rust.md) -- error handling, test time budgets, the one-integration-harness rule

## The pieces

- `simulation.rs` is what a host simulates with: a `Compilation` (what a model comes to and everything there is to say of its project, which a host can keep while the contents stay the same), a `Simulation` (a model ready to run, any number of times), and a `Run` (which stops at any step, is read and given other numbers, and goes on).
  All of it is worked out from the contents of the project, each time in one batch.
  `build_sim` is a run in one call.
- `project.rs` gives simlin-compiler a project, and is all that knows both data models.
  Queues are opened, shown, edited and saved, and not simulated: `not_run` there is the one place that says so, a sentence for the variable that has one (`ErrorCode::NotSimulated`), for which no edit is refused.
- `findings.rs` puts what simlin-compiler finds into the product's own words and codes, and adds what is of the project as a document (a save step that is no whole number of steps).
  A host asks `diagnostics` or `Compilation::diagnostics`.
- `diagnostic.rs` is one thing there is to say of a project: the typed error (`DiagnosticError`, of an equation, a model or units) and the model, variable and severity it is filed under.
  Consumers read `code()`, `category()`, `location()`, `reason()` and `is(category, code)` rather than matching arms.
  An error about one element of an arrayed variable names it (`Diagnostic::element`), and its span is then in that element's own equation where it has one.
- `errors.rs` is `FormattedError`/`FormattedErrors`, the one presentation of a `Diagnostic`, which the CLI, libsimlin and the MCP servers share.
  `details` is `Diagnostic::reason`, and `ErrorCode::description` where there is none, so it is always there, for a consumer that names the variable itself.
  `message`'s summary line joins the code's name to that (`code -- reason`), for terminals and language-model clients.
- `units.rs` is what a host is told of units.
  It is among `Compilation::diagnostics`; `units::check` is for a host that compiles nothing, and `units::UnitReader` reads texts of units by what a project declares.
- `loops.rs` is the feedback loops of a run and of a model as every host shows them ("Loops" below).
- `reads` is what each variable of a model reads, by the names its texts have, a conveyor's options among them, for the diagram's links, the layout and the agent tools.
- A host that is WebAssembly can have a run's steps worked out by code that simlin-compiler generates: `wasm` is that, and `Run::inner` the run to give it to.
  What a run gives is the same.
- `key.rs` is a project as a simulation reads it, as a number: hosts compare it through libsimlin's `simlin_project_get_simulation_key` before simulating again, and the agent tools keep runs fresh by it.
  Every type of the datamodel is destructured there without `..`, leaving out what no run reads (diagrams, notes, sectors, units, uids; a pinned loop's description; a table's y scale, and its x scale beside written x points), so a field that is added is a compile error until the key says whether it counts.
  `key_tests.rs` takes each type's field list from a pattern that must name them all (`fields!`, `variants!`) and fails for a field or variant with no row.
  Text is hashed as written, so a respelled equation or a case-only rename moves the key: it may call one simulation two, never two one.

The columns of a run's results are the clock's time first (`results::TIME_OFF`), then the variables, by name; one that is named `time` takes the clock's name for itself.
A lookup table and a variable that the compiler made on the way have none.

## Loops

Nothing is asked of a run before it is made: its loops are worked out when a host asks (`Run::loops`, or `Simulation::loops_of` with the run's `History`), and a run that nobody asks pays nothing.
There is no mode, and no list of loops that a host has to choose between because of a model's size.

- **A number is one loop, and a letter says what it was.**
  The loops of the model's structure are numbered, `r1`, `b2`, `u3`, and a loop of a run has the number it has there (`Family::id` is what is matched), so a number is one loop in every run of a model.
  The letter is of the run: the loop that is `r1` in one can be `b1` in another, and `LoopAnalysis::find` goes by the number alone.
  This holds only where the structure's loops can all be listed: where there are more, its own are `s1`, `s2`, ... and a run's are numbered by how much they matter in it, which says nothing of another run.
  `r1[north]` is the loop of one element, with the letter of what that one was.
- **There is one list** (`LoopAnalysis::list`), which every host shows: the loops that an array's elements have alike are one entry, with each element's in it by itself, scores and all (`LoopSummary::elements`).
  Partitions and periods are of the entries; `LoopSummary::group` says which elements' loops are measured against each other, and `LoopAnalysis::periods` when each of some such loops led.
  simlin-compiler says where elements of an array meet in a total (`Group::meets`), and no loop leads there.
  A line for a whole array is led by its elements' mean, which can be true of none of them, so where no one loop is among those that led in each it says what led in which (`Elements`, the one rule of that, which every host's words come from).
- **What the model calls a loop** is known by the loop's variables as a set, a module as one of them (`given_names`), and a loop with a name is always listed if it acted.
  A name of what is no loop is told of with the rest that there is to say of loops (`loop_advice`), once somebody asks for them.
- **A loop that did not act is not left out**: the model's others come last, where they can all be listed (`LoopSummary::has_acted`), and a run in which nothing moves has the model's loops and `has_scores` is false.
  `LoopAnalysis::note` says why there, in the words that every host shows.
- **An answer that is not whole says so**: `LoopList::total` is how many entries there would be with none left out, `LoopList::is_whole` whether that is what is listed, and `LoopAnalysis::every` which saved rows were scored.
  Every host says each of these where it shows loops.
- **Where nobody has a run, one is made to see the signs** (`Compilation::loops`, `Compilation::links`): of a link whose equation settles no sign what is told is what a run with the model's own values shows, and a loop has the sign of its links.
  A loop that has a link that did nothing there, or was of both signs, has none.
  A model that does not run, or would for more than about a second, has what the equations settle, and those of a `Simulation` are the equations' alone.
- **A loop that the method has no rule for has no score, and is listed and says why** (`LoopSummary::not_scored`, "passes a leak", which every host shows in this one form): one that passes a leak of a conveyor, or what says how a conveyor carries ([conveyors.md](/docs/design/conveyors.md)).
  It comes from the model's structure, after the loops that acted; where that has too many loops to list, the simplest twenty come with the run (`FEW_UNSCORED`), and `LoopAnalysis::leaves_out_unscored` says that there are more.
  Shares are then of what the others did, which `LoopAnalysis::note` says wherever shares are shown, with the partition (`LoopPartition::leaves_out`).
- The links of a model that does not compile are what its variables read, with no signs.

## Tests

- Unit tests live beside their code, either inline or in a sibling `*_tests.rs`.
  The integration tests, benches and examples are [simlin-tests](/src/simlin-tests/CLAUDE.md), and what the language means is held in simlin-compiler.
- `test_common::TestProject` is the model builder, exported behind the `test-support` feature for sibling crates' tests; `test_common::simulate` runs a project as every host does.
  A fixture is what production produces: build models through `TestProject`, `open_xmile` or `open_vensim`, and ask of them what a host asks.
  Never add a second way to compile or run a model for a test to compare with.
- A test too heavy for the default suite is a gate: `#[ignore = "<what it sweeps>; run under the gates profile"]`.
  `#[ignore]` means exactly "needs an optimized build", so every ignored test passes under `scripts/gates.sh` (the `gates` cargo profile: optimized, with debug assertions and overflow checks), which CI's `gates` job runs on every push to main and every pull request to main; a test that records a known defect asserts the defect in the default suite instead.
  The default suite's budget is CPU-seconds on four cores (`docs/dev/rust.md`); test a threshold with a test-only override, not a fixture large enough to trip it.

## Cargo features

`ai_info` (the signature that Stella puts in a file) and `test-support`.
