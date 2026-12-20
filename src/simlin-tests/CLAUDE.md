# simlin-tests

The engine crates' black-box tests, benchmarks and instruments.
They are one package because they use every crate at once: a crate's own unit tests cannot, without depending on what is built on it.
Nothing depends on this package, and all of its dependencies are dev-dependencies.
See the root `CLAUDE.md` for the development rules and [Rust standards](/docs/dev/rust.md) for test time budgets and gates.

- `tests/integration/` -- the one integration harness: add a `mod` to `tests/integration/main.rs`, never a new `tests/*.rs` file.
  It holds the model corpus (`tests/integration/simulate.rs` and its neighbours run every corpus model as a host does and on the bytecode VM), round trips of the file formats, Loops That Matter on whole models, and the VDF parity harness.
  `recorded.rs` holds every corpus model to what it gave when it was last recorded, in `recorded/`: its numbers, what is said of it as it is and broken in each of `ways_to_break.rs`' ways, its loops and its links.
  `scripts/gates.sh recorded` with `RECORD=1` in the environment writes the recordings anew, and the diff is what a change of the engine changes for a person; where a tool's own output is under `test/`, that is the measure and not the recording.
  `corpus.rs` has the models' paths and opens them.
  `array_values.rs` holds array equations to values worked out by hand or read off Vensim's output, in a host's run and on the VM, and says of each that one of them refuses what the other does.
  `two_engines.rs` holds simlin-compiler and the bytecode VM to each other over the corpus in everything a run has, with a list of what they differ in, and `two_engines_loops.rs` does so for the loops and links of a run.
  `conveyors.rs` holds conveyors to what is known of them from outside: the three real models that have any, and random ones to what must be so of every conveyor and to the bytecode VM, with a list of the causes that they differ by.
  `what_is_said.rs` holds what a host has to say of a project to what the bytecode pipeline says, over the corpus as it is and with every model broken in many ways (`BREAKS`), each in a few places, with a list of what differs and why that fails when an entry stops differing.
  `units_side_by_side.rs` does the same for what the two say of units, and `units_of_large_models.rs` holds C-LEARN and World3 to having nothing wrong with theirs.
- `tests/vm_alloc.rs` -- that the VM's step loop allocates nothing; a binary of its own because it installs a counting global allocator.
- `benches/` -- Criterion benchmarks ([benchmarks.md](/docs/dev/benchmarks.md)).
- `examples/` -- instruments: programs that print a measurement or write a report for a person.
  Each lists the `instruments` feature, so a plain `cargo test` links none of them and `cargo clippy --all-targets --all-features` still checks them all; run one with `cargo run --release -p simlin-tests --features instruments --example <name>`.

No test here is gated on a feature: a gate that is off compiles its test away without a word (GH #925), so the package's dependencies ask for what the tests need.
The one exception is data a corpus model keeps in a spreadsheet, which needs `ext_data`; `scripts/gates.sh` turns it on.

Fixture paths are relative to this directory, which is where cargo runs the tests.
