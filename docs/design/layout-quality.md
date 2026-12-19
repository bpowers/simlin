# Diagram layout: the cost, the search, and the eval harness

Simlin generates stock-and-flow diagrams for models that have none: an agent building a model over MCP, a notebook user patching a model from Python, an imported equation file.
This document describes what a good diagram is taken to be (`src/simlin-layout/src/cost.rs`), how one is found (`anneal`, `compose`, `insert`), and how to tell whether either got better (`src/simlin-tests/examples/layout_eval/`).

A diagram is searched for, not computed.
There is one cost, over the diagram exactly as it will be drawn, and one search, over everything a modeler decides about a diagram.
A diagram that looks wrong is either priced wrong or not found, and the two are told apart by asking what the cost says about a better one.
No pass tidies what the search leaves: a rule that lives outside the cost is one the search works against.
(What an edit creates is still held to the editor's own hard rules afterward -- the flow invariants, and no created shape on another -- which a search among things that may not move cannot promise.)

## The scene

`scene.rs` reads any view -- generated, hand-drawn, imported -- into what the renderer draws and nothing else: shapes at their drawn size, names at the width the diagram's font gives them, pipes as their polylines, links as the arcs `diagram::connector` draws, arrayed variables as their stack of copies.
`scene_tests.rs` checks the links against `connector_polyline` and the names against `label_bounds`, so a change to the renderer that the scene does not follow fails there.

## The cost

The cost is a sum of charges, each one thing a modeler would point at.
Two links crossing costs 1, and every other charge is set against that.
No charge is negative, so a partial sum bounds the whole from below, which the search relies on.

| term | what is charged |
|---|---|
| `shapes` | two shapes, or a shape and a pipe, on or close against each other |
| `names` | a name on or close against another name, a shape, or a pipe |
| `link_under_shape` | a link under a shape it does not join, or an arrowhead behind an arrayed variable's copies |
| `link_through_name` | a link or a pipe through a name, its own included, and an arrowhead under a name's halo |
| `crossings` | two links crossing, more so at a glancing angle |
| `pipes` | a link across a pipe or along one, and two pipes crossing or running together |
| `angles` | lines at a node too close in direction to tell apart |
| `link_length` | a link too short to show its arrow, or long to follow |
| `link_bow` | a link bowed more, or less, than its place asks for |
| `loops` | a feedback loop that does not read as one: how far its outline is from a circle |
| `flows` | a pipe that bends, runs right to left or between stocks up or down, is cramped or stretched, or meets its stock off the middle of a face; a stock filled but not from its left, or drained but not to its right |
| `name_placement` | a name on a less usual side, or long on one line; a chain's stocks named on different sides |
| `alignment` | related variables that share neither a row nor a column |
| `extent` | the page the diagram takes, and its proportions |
| `ghosts` | a variable drawn a second time, which a reader has to look up |

`view_cost` divides the sum by the variables drawn, so diagrams of different sizes compare.
`read_view` returns every charge with its place on the diagram; it runs the same code as the search's inner loop with a recording sink, so the harness's overlays, the score, and what the search minimizes cannot disagree.

The weights are the modeling conventions of published Stella and Vensim diagrams as the corpus's references show them -- chains on a row, left to right; parameters beside what they feed; loops round; names under shapes and over arcs -- set against each other by looking at what the search found under them.

## The search

`anneal.rs` is simulated annealing over node positions, name sides and line breaks, link bows, pipe routes, and where a chain's stocks sit, one at a time and in the groups a modeler drags as one.
Every proposal is charged exactly: the part of the cost it can touch is summed before and after, over the scene the final score is of, and given up as soon as it cannot be accepted.
`a_plan_is_charged_exactly_and_undone_exactly` checks that against the whole cost for every kind of proposal, on views holding every kind of element.
A descent (`settle`) follows, trying every name side, bow, and small or aligning move until nothing improves.

A pipe is not drawn by its points but by what a modeler decides about it (`backbone.rs`): which face of each stock, where along it, how far out a cloud, where the valve.
Every pipe is therefore axis-aligned and attached whatever the search moves; `every_route_draws_a_sound_pipe` checks each against the flow invariants.

Where a search ends depends more on where it starts than on how long it runs, so `compose.rs` races: many starts briefly, the best of them longer, the best of those to the end.
A start shapes each chain on a grid (`backbone`), then places everything by how far apart it is in the model (`arrange`).
Parts of a diagram that share no link are drawn on their own and packed onto one page.

In a diagram too large to follow every link, `ghosts.rs` draws a variable again beside far readers of it, where the links that replaces cost more than a lookup does.
A link on a short feedback loop is always drawn whole.

`insert.rs` sets what an edit adds into a diagram that stands: each new thing is put down where it costs least among what is already placed, and the same search then moves the new things only.

Everything is decided by the seed, whatever the number of threads.

## The eval harness

```
cargo run --release -p simlin-tests --features instruments --example layout_eval
```

Knobs (environment variables): `LAYOUT_EVAL_MODELS` (corpus keys), `LAYOUT_EVAL_TIERS` (`small,medium,large`), `LAYOUT_EVAL_EXTRA` (`key=path` ad hoc models), `LAYOUT_EVAL_SEEDS` (default 25), `LAYOUT_EVAL_OUT` (default `target/layout-eval`), `LAYOUT_EVAL_COMPARE` (a previous run's output dir), `LAYOUT_EVAL_WRITE_BASELINE`, `LAYOUT_EVAL_REPLAY_STEPS` (0 skips the replay), `LAYOUT_EVAL_EDITS=0` (skips the edit scenarios).

For each corpus model it:

- sweeps the seeds, pricing each layout (the algorithm's quality distribution, summarized benchstat-style in `eval_stats`);
- runs `generate_best_layout` once, timed -- the layout a user gets and what it costs;
- replays building the model from empty over a few edits (`LAYOUT_EVAL_REPLAY_STEPS`, default 4) -- each stock-flow chain arriving whole, then the other variables nearest the backbone first -- syncing the diagram after every edit the way MCP `edit_model` and pysimlin's patch sync do, and prices the final diagram: what an agent or notebook user ends up looking at, which can differ sharply from a fresh layout because incremental layout preserves everything already placed;
- renders the hand-drawn reference, the same with its names placed as ours would be (`with_names_placed`), the production and incremental layouts, and the median and worst seeds to PNG, with `*_defects.png` overlays of every charge worth seeing and a `*.view.json` of every rendered view;
- runs the taste battery on the reference and the production layout;
- drives the edit scenarios (below).

It writes `metrics.json` (per-term breakdowns, timings, taste checks), `corpus.json` (per-seed samples), and `index.html` (a contact sheet plus the corpus-wide taste matrix).

### The corpus and its references

`src/simlin-tests/examples/layout_eval/corpus.rs` grades how far each model's shipped diagram can be trusted:

- **Curated**: one view authored in Stella or Simlin, whose drawing conventions the renderer reproduces; its cost is directly comparable to a generated layout's.
- **Imported**: one Vensim view.
  Its arrangement is a trustworthy exemplar, but Vensim draws a variable as its wrapped name, so the names our renderer imposes are not what the author saw; compare the reference with its names placed instead.
- **MultiView**: several views the importer stacks into one diagram with group boxes -- an exemplar of decomposing a large model, not one comparable diagram.
- **None**: no shipped diagram.

The corpus spans textbook models, the default projects, AI-built models, module and array models, and large published models, in three size tiers.

### Taste checks

`taste::degrade` applies edits every modeler would call regressions -- crowd the diagram (`Cramp`), spread it (`Inflate`), scatter free nodes (`Jitter`, `Shuffle`), park the most-used parameter across the diagram (`Exile`), drop one node on another (`Stack`), flatten curved links (`StraightenLinks`) -- moving only what a person drags by hand and keeping each link's bow.
The cost must charge each, on every layout it generated.
It need not on every reference: a hand-drawn diagram that covers its own names may be improved by being scattered.

### Comparing runs

`LAYOUT_EVAL_COMPARE=<dir>` diffs a run against an earlier run's `corpus.json`: per-model Mann-Whitney verdicts over the seed samples, and a paired Wilcoxon signed-rank test over the models' shifted-log median ratios for the aggregate.
The contact sheet shows the earlier run's term values beside the current ones.
The committed baseline (`src/simlin-tests/examples/layout_eval_baseline.json`, see its README) is diffed the same way on every run.
Both compare the search, under one cost; they say nothing across a change to the cost.

## Evaluating edits

A diagram an agent or a notebook user edits is synced after every patch by `incremental_layout`.
Its quality is not one static score: a sync must leave alone what the edit did not touch, keep the view consistent with the model, and put what it creates somewhere sensible.
`edit_audit` states that contract from an edit's inputs and outputs alone, in three layers:

- **Scope.** An untouched element comes back exactly as it was.
  Touched is derived from the two models and the patch: a deleted variable, a renamed one (only its name changes), a ghost the edit leaves no link at (it goes), one whose kind changed (rebuilt, keeping its center unless it became a flow or its new shape there would cover another shape), a flow whose attachment changed.
  A link whose dependency survives keeps its uid, endpoints, polarity, and shape, and a link drawing no dependency the model has survives unless the patch edits its reader, which a rename is not.
  A connector the view did not draw is drawn only into a variable the patch names or between elements drawn for the first time, and a variable the view did not draw is drawn only when the patch names it: what an author left out elsewhere stays out.
- **Consistency.** Every variable drawn once with its kind, references resolve, links and drawn dependencies agree, flows attach where the stock lists say, and every flow the sync created or changed holds the strict flow invariants (`editing::invariants`).
  Only findings the edit introduced count, so an imported view's own inconsistencies are not charged to an edit.
- **Placement.** What the sync created or changed does not cover another shape it did not already cover before the edit, and a pipe it routed does not pass through a stock that is not one of its ends.

It also records what it does not charge: how far rebuilt elements moved, and the diagram's cost before and after.

`edit_scenarios` generates the edits for any model -- restate a variable, add or delete a parameter, insert an intermediate, delete a flow or a middle stock, detach a flow, turn an aux into a stock, rename (with the rename operation, and the way an agent without one does it), add a flow between two stocks, close a loop, extend a chain, add a side flow, add a sector, add then undo -- picking targets deterministically, and runs each through `apply_patch` and the production sync rule, auditing every step and checking that two syncs of one edit agree and that an edit expected to return the original view does.

The unit battery (`edit_scenarios_tests.rs`) drives every scenario over hand-drawn and imported views and pins every finding in `KNOWN_DEFECTS`, one row per (fixture, scenario, finding) naming the defect: a finding no row expects fails, and so does a row that no longer reproduces.
The harness runs the same scenarios over the whole corpus and writes `edits.json` and `edits.html`, with each run's last step rendered before (removed elements marked) and after (created, changed, and every located finding marked).

## The improvement loop

1. Run the harness on the current code into one directory.
2. Look at the production renders and their overlays.
   A defect the eye finds that no mark covers is a blind spot in the cost; a mark over something that reads fine is a false positive.
   Either means the cost needs work before its number can be trusted.
3. A defect that is marked was not avoided: was it worth it, to the cost, for something worse elsewhere -- then a weight is wrong -- or is there a cheaper diagram the search does not reach -- then it lacks a move, a start, or time.
   Pricing a better diagram, drawn by hand or found from another seed, answers which.
4. Run the changed code into another directory with `LAYOUT_EVAL_COMPARE` pointing at the first, read the verdicts and timings, and look again.
   Keep a change only when the pictures improve.
   A change that improves the number while the picture gets worse means the cost is wrong, not the diagram.
5. After landing an improvement, re-seed the committed baseline.

The hand-drawn references are ground truth for arrangement.
A generated layout costing less than an exemplary Curated reference is a prompt to look, not a win: either the generator truly beat the author, or the cost is missing what the author got right.
