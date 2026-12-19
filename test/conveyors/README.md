# Conveyor test fixtures

Models that exercise XMILE conveyor stocks, per
[docs/design/conveyors.md](/docs/design/conveyors.md).

Two engines read them, and what holds each to what is known is in `src/simlin-tests/tests/integration`:

- simlin-compiler, which every host runs a model with, runs all of them but `queue_coupled_conveyor.xmile`: it has a queue, and queues are opened and saved but not simulated.
  `two_engines.rs` compares it with the bytecode VM, column for column, and `conveyors.rs` holds the three real models to what is known of their numbers from outside.
- The bytecode VM and generated WebAssembly run all but the three real models.
  `simulate_special_path` in `simulate.rs` compares those two, and each model with what it is after a round trip through each format.

**Every model file in this directory is accounted for by name** in `simulate.rs`: `CONVEYOR_CORPUS_FIXTURES` gives each a test, and `BLOCKED_CONVEYOR_FIXTURES` has the reason why the bytecode VM refuses one.
`conveyor_fixture_directory_is_fully_accounted_for` fails for a model file that is in neither.

Only `depreciate` has numbers from outside, `depreciate.csv`.

## Files

| File | Source | License | Conveyor features |
|------|--------|---------|-------------------|
| `minimal_conveyor.xmile` | hand-authored (this repo) | project | transit time + capacity, single outflow, no leak. Initialized at its steady state (`V = 250·4 = 1000`), so contents and outflow stay constant. |
| `arrayed_conveyor.xmile` | hand-authored (this repo) | project | one independent belt per element, per-element transit time |
| `leaky_conveyor.xmile` | hand-authored (this repo) | project | two leak flows with different path zones. Each leak drains to its own sink, so conservation is a checked column. |
| `conveyor_containers.xmile` | hand-authored (this repo) | project | `SUM`/`MEAN`/`MIN`/`MAX`/`STDDEV`/`SIZE` over a belt, `conv[j]` slat access, `INIT(SUM(belt))`. Seeded at the steady-state fill and then ramped, so no two slats carry the same volume and a reducer that folds the wrong slats cannot coincide with the right answer. |
| `discrete_conveyor.xmile` | hand-authored (this repo) | project | whole-unit admission + quantization carry, per-time-unit `<in_limit>` |
| `queue_coupled_conveyor.xmile` | hand-authored (this repo) | project | a queue that feeds a discrete conveyor, with the queue's `<overflow/>` |
| `depreciate.stmx` | climateinteractive/SDEverywhere | MIT | a conveyor in a module, filled along its whole length (`isee:spreadflow="even"`) |
| `sir_social_distancing_mixnot.stmx` | peterhovmand/COVID-19-SD-generic-structures | CC BY 4.0 | conveyors in modules, a transit time that is a variable, an inflow spread by a table (`isee:spreadflow="dist"`). `dt = 1/4`, Days, 0–100. |
| `covid19_severity.stmx` | peterhovmand/COVID-19-SD-generic-structures | CC BY 4.0 | transit time + leakage (`<leak/>` flows) + arrayed conveyors (`Severity` dim) + `exponential_leak="true"` |
| `reference_prototype.py` | this repo | project | Not a model: what the bytecode VM's conveyors do in each time step, in plain Python. `python3 test/conveyors/reference_prototype.py` prints worked examples and asserts what holds of each. |

## Provenance and attribution

### peterhovmand/COVID-19-SD-generic-structures

- Repository: https://github.com/peterhovmand/COVID-19-SD-generic-structures
- Commit: `4da2febd19953efb9816425678f1c5e246ceac3a` (2020-04-18)
- License: Creative Commons Attribution 4.0 (CC BY 4.0),
  https://creativecommons.org/licenses/by/4.0
- Authors: Karim Chichakly, Bob Eberlein, Mark Heffernan, Peter Hovmand.
  (Chichakly and Eberlein are isee/Ventana principals, so the XMILE encoding is
  authoritative.)
- `sir_social_distancing_mixnot.stmx` = repo path
  `Disease duration distribution/SIRSocialDistancingMixNot.stmx`
- `covid19_severity.stmx` = repo path
  `Assymptomatic expression/Covid-19-Severity.stmx`

CC BY 4.0 requires attribution; this section satisfies it. Do not remove.

### climateinteractive/SDEverywhere

- Repository: https://github.com/climateinteractive/SDEverywhere
- Commit: `d427130626b9f95502acee25dede81af2f8483bb`
- License: MIT, Copyright (c) 2016-2024 Todd Fincannon and Climate Interactive / New Venture Fund
- `depreciate.stmx` and `depreciate.csv` = repo paths `models/depreciate/depreciate.stmx` and `models/depreciate/depreciate.csv`.
  Both came with commit `573ff15` there ("add initial set of XMILE sample models"), by an author at isee; that the numbers are Stella's own is likely, and not written down.
  Vensim's run of the same model by its `DEPRECIATE STRAIGHTLINE` (`models/depreciate/depreciate.dat` there) has the same ones.

### Other candidates (not vendored)

Available in the same peterhovmand repo if more coverage is needed:
`Extinction/SIRSocialDistancingExtinction.stmx` (1 conveyor),
`Disease duration distribution/IC for K.stmx` (17 conveyors + 10 leak flows),
`Special populations/COVID-19-ICU08.stmx` (4 conveyors, complex).

`henriksen-marcus/Moose-Gamification` (`STELLA/MODEL/Forest.stmx`, Apache-2.0,
commit `03c74bc9`) has 20 conveyors with varied transit times and 7 leak flows,
but every conveyor stock is initialized with `RANDOM(100, 200)`, so it is
non-deterministic and unusable as an exact oracle without stripping the random
initializers. Kept out of the vendored set for that reason.

No open-source model was found that exercises conveyor `<capacity>`,
`<discrete>`, `<in_limit>`, `<arrest>`, or an upstream queue; that is why the
capacity, discrete, `<in_limit>`, and queue-coupling fixtures above are
hand-authored.

`<arrest>` and `<sample>` have no fixture, nor do `<leak_integers/>`, an initial list, or a transit time that changes.
`src/simlin-compiler/src/tests/conveyors.rs` has what each does, in a few lines each, and `conveyors.rs` makes random models of them all.

### Search method note

GitHub code search does not index `.stmx`/`.xmile` file *content*, so
`extension:stmx`, `path:*.stmx`, and content queries like `"uses_conveyor"` all
return nothing. The only query that surfaced real Stella models was
`"<conveyor>" language:XML` (which also returns a lot of AnyLogic/game/i18n
noise to filter out).
