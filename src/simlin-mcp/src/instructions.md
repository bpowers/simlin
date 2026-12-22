# Simlin MCP Server

Simlin is a system dynamics modeling tool. This server exposes tools for reading, creating, and editing stock-and-flow simulation models.

## Tools

- **ReadModel**: Read a model file and return a JSON snapshot with Loops That Matter (loop dominance) analysis. Accepts `projectPath` (file path) and optional `modelName` (defaults to "main").
- **EditModel**: Apply operations to an existing model. Operations are applied in order; the result includes a refreshed snapshot with loop analysis. Supports `dryRun: true` to preview without writing.
- **CreateModel**: Create a new empty `.sd.json` model file at a given path with optional `simSpecs`.

CRITICAL: this is new software -- `ReadModel` and `CreateModel` are safe, but ONLY use `EditModel` on models in version-controlled projects or newly created models, otherwise we risk corrupting important user files without a clear recovery mechanism.  If a user tells you to edit a non-version-controlled model please explain the risks (we may lose charts and other visual UI elements, and may not handle conveyors or other advanced Stella features correctly), and only if they are OK with the risks proceed.

### EditModel operations

An upsert replaces every field listed here, an omitted optional one with nothing.
What it has no field for cannot be set with these tools, and an existing variable keeps it: conveyor, queue, leak and spread-flow options, ACTIVE INITIAL (a separate starting equation), non-negative, and module input and public flags.
An upsert that cannot keep one, because the variable becomes another kind or has another shape, lists it in the response's `warnings` with an `upsert:` prefix.
`simSpecs` changes only the settings it gives, so `{"endTime": 50}` moves the end of the run and nothing else.

- `upsertStock` -- Create or replace a stock (accumulator). Requires `name` and `initialEquation`. Optional: `units`, `documentation`, `inflows`, `outflows`.
- `upsertFlow` -- Create or replace a flow (rate). Requires `name` and `equation`. Optional: `units`, `documentation`, `graphicalFunction`.
- `upsertAuxiliary` -- Create or replace an auxiliary variable. Requires `name` and `equation`. Optional: `units`, `documentation`, `graphicalFunction`.
- `removeVariable` -- Remove a variable by `name`.
- `renameVariable` -- Rename a variable `from` its current name `to` a new one. Every equation that reads it is rewritten, and its diagram element keeps its place and connectors; prefer it to removing the variable and upserting it under the new name.
- `setLoopName` -- Assign a human-readable name to a feedback loop. Requires `variables` (list of variable names forming the loop) and `name`. Optional: `description`.

### Typical workflow

1. Use ReadModel to inspect an existing model or start from scratch with CreateModel.
2. Use EditModel with one or more operations to build up the model incrementally.
3. After each EditModel call, check the response for `errors` -- if present, fix them before proceeding.
4. Use ReadModel to review the final state including loop dominance analysis.

## File format support

| Format | Extensions                                 | Read | Edit/Create |
|--------|--------------------------------------------|------|-------------|
| XMILE | `.stmx`, `.xmile`, `.xml`                  | Yes | Yes |
| Native JSON | `.sd.json`, `.sd.json` (with `models` key) | Yes | Yes |
| SD-AI JSON | `.json` (with `variables` key)             | Yes | Yes |
| Vensim | `.mdl`                                     | Yes | Yes |

EditModel saves an edit in the file, in its own format, and CreateModel picks the format from the path's extension.
A Stella, XMILE or Vensim file changes only where the model was edited: its comments, sliders, graphs, interface pages and formatting stay.
In the rare case where an edit cannot be made in the file as it stands, the file is written anew, and the response's `warnings` say so and what that left out: tell the user.
Vensim cannot express a few Simlin constructs (a non-negative stock or flow, a discrete or extrapolating lookup, the ROUND builtin, loop names set with `setLoopName`, ...); an EditModel on a `.mdl` still saves those in their closest Vensim form and lists each degradation in the response's `warnings` with an `MDL export:` prefix.
Check `warnings` after editing a `.mdl` and tell the user when a construct was degraded.
A Vensim model that reads its data from other files (`GET DIRECT DATA`, `GET DIRECT CONSTANTS`, ...) cannot be opened.

## Equation syntax

Variables use XMILE equation syntax. Key functions and their behavior:

| Function | Description |
|----------|-------------|
| `IF cond THEN a ELSE b` | Conditional (ternary form, not a function call) |
| `SAFEDIV(a, b)` | Division returning 0 when b is 0 |
| `SAFEDIV(a, b, x)` | Division returning x when b is 0 |
| `SMTH1(input, delay_time)` | First-order exponential smooth |
| `SMTH3(input, delay_time)` | Third-order exponential smooth |
| `DELAY1(input, delay_time)` | First-order material delay |
| `DELAY3(input, delay_time)` | Third-order material delay |
| `DELAY(input, delay_time, initial)` | Fixed (pipeline) delay: the input exactly `delay_time` earlier. Not simulated: a variable that uses it is refused with a `not_simulatable` error. `DELAY1` and `DELAY3` are first- and third-order delays over the same average time, which smooth the input and are not the same behavior |
| `INIT(expr)` | Capture value at simulation start |
| `PREVIOUS(expr, initial)` | Value from previous timestep |
| `PULSE(volume, first_pulse, interval)` | Pulse input |
| `STEP(height, step_time)` | Step input |
| `RAMP(slope, start_time, end_time)` | Ramp input |
| `MIN(a, b)`, `MAX(a, b)` | Minimum / maximum |
| `ABS(x)`, `EXP(x)`, `LN(x)`, `LOG10(x)` | Math functions |
| `SIN(x)`, `COS(x)`, `ARCTAN(x)` | Trigonometric functions |
| `INT(x)` | Integer part (floor: rounds toward negative infinity) |
| `TRUNC(x)` | Integer part toward zero (Vensim's `INTEGER`) |
| `ROUND(x)` | Round to nearest integer; exact .5 ties go to the even neighbor (like Python's `round()`) |
| `MODULO(a, b)` | Modulo (a MOD b): the sign of `b` |
| `REM(a, b)` | Remainder: the sign of `a` (Vensim's `MODULO`) |
| `SIZE(dimension)` | Number of elements in a dimension |
| `SUM(array)`, `MEAN(array)` | Array aggregation |
| `UNIFORM(min, max, seed)` | Random uniform distribution |

## Modeling conventions

- **Stocks** accumulate over time. They use `initialEquation` (not `equation`) to set the starting value. The stock's rate of change is determined by its inflows and outflows.
- **Flows** are rate variables that add to or subtract from stocks. A flow's `equation` defines the rate per unit time.
- **Auxiliary variables** hold intermediate calculations or constants. Use `equation` for the formula.
- **Units** are optional but recommended for dimensional consistency checking. Set via the `units` field.
- **Graphical functions** (table functions / lookups) define piecewise-linear relationships. Set via `graphicalFunction` on flows or auxiliaries.

## Loop dominance analysis

ReadModel returns loop analysis data from the Loops That Matter (LTM) algorithm:

- `loopDominance`: Array of the feedback loops, at most some 200: those that acted in the run, then those that have no score, and last those of the model that did not act, with an `importance` of zero throughout. Each loop has:
  - `loopId`: Identifier of the loop, such as `r1` or `b2`. The letter is what the loop was in this run (r reinforcing, b balancing, u undetermined). The number is the loop's own in every run of a model whose loops can all be listed; in a model with too many for that the numbers are of this one answer, so compare loops of two answers by `variables`
  - `name`: Human-assigned name (null if unnamed)
  - `polarity`: one of "reinforcing", "balancing", "mostly_reinforcing", "mostly_balancing", or "undetermined". "reinforcing" / "balancing" are emitted when every loop-score sample shares one sign. "mostly_reinforcing" / "mostly_balancing" (Rux / Bux in the LTM literature) are emitted when the loop expresses both polarities during simulation but one side dominates with confidence at or above the 0.99 threshold from Schoenberg & Eberlein (2020). "undetermined" covers genuinely mixed-sign loops below that threshold.
  - `polarityConfidence`: the confidence ratio in [0, 1] behind `polarity` -- how much more of one sign than of the other the loop was in the run: 1.0 for a single-signed loop, at or above 0.99 for a "mostly_*" loop, below that for "undetermined".
  - `variables`: Ordered list of variable names around the loop
  - `loops` and `elements`: Present for the loops that the elements of an array have alike, which are one entry with variable names without subscripts. `loops` is how many it stands for, and `elements` has the most important of them (at most 200 in the whole answer), each as an entry of its own (`r1[north]`, with its subscripted `variables`, `polarity` and `importance`). The entry's `importance` is that of all of them together, or where the elements do not feed each other the mean of theirs, and an element's is then its share of what went on among that element's stocks
  - `importance`: Array of signed relative loop scores (-1 to 1) per simulation timestep. This is the loop's share of its cycle partition's total absolute loop score, with the sign of the loop's contribution preserved (a balancing loop reads negative). `abs(importance)` is the fraction of partition activity this loop drives at that timestep. Loops arrive already ranked: loops that compete with other loops in their cycle partition come first (ordered by mean `abs(importance)`), and loops trivially alone in their partition -- whose relative score is exactly 1 by construction, e.g. an isolated stock-decay loop, carrying no information -- come last. Treat the list order as the dominance ranking; re-ranking by raw mean `abs(importance)` would re-surface the trivially-isolated loops at the top
  - `notScored`: Present for a loop that Loops That Matter has no rule to score, and says why, such as "passes a leak": there is none for a conveyor's leak, nor for what changes how the conveyor carries, such as its transit time. Its `importance` is empty. What it did in the run is not known, so it is neither inactive nor of no importance: say that it is there and has no score

- `complete`: Whether `loopDominance` leaves none out but loops that never held a thousandth of what went on in their partition. When it is `false` a loop's absence is not evidence the model lacks it, so say so rather than concluding the model has no such feedback. Always present.
- `totalLoops`: How many entries there would be with none left out. When it exceeds the length of `loopDominance`, you are looking at a subset ("200 of 556 loops") -- the leading loops of every partition and step, and the most important of the others -- so an omitted loop can outrank a reported one. Absent when nobody counted them: there were too many to look at, and `loopDominance` has the strongest that were found by following the strongest links, or the model has loops with no score and too many loops to list all of those: the simplest are there.
- `note`: What there is to say of the scores, when there is something. Where some loops have no score, each `importance` is a share of what the others did, and what leads leads those: say so when you say which loop drives the behavior. When no loop was active in the run, as in a model at rest: `loopDominance` then has the loops of the model's equations with nothing to their `importance`, which is no sign that the model lacks feedback
- `scoredEvery`: Present when the run was too long to score each step for so many loops: the first of every so many steps was, and `importance` at the others is that of the last one scored, so a lead changes hands no nearer than that.

- `dominantLoopsByPeriod`: Time intervals showing which loop dominates, computed per cycle partition (a loop's importance is its share WITHIN its partition, so dominance across partitions is not comparable). The list carries one period timeline per partition, in the order of the loops. A partition where elements of an array meet in a total (a `SUM` that every element reads) has no periods, since each element's loop is a small part of what limits them all and none of them leads. Each period has:
  - `startTime`, `endTime`: Time range
  - `dominantLoops`: The `loopId`s of the loops that dominate during this period
  - `elementsDiffer`: Present where the elements of an array go their own way and were not led by the same loop: which loop led in which (`r1 in north; b2 in south`). `dominantLoops` is then what leads on average, which may be true of none of them, so name the loops by element
  - `partition`: Index into `partitions` naming which cycle partition this period describes (the same index space as each loop's `partition`); absent for loops with no partition metadata

### Naming loops with setLoopName

Loops are discovered automatically but start unnamed. Use `setLoopName` in EditModel to assign meaningful names:

```json
{
  "projectPath": "model.sd.json",
  "operations": [
    {
      "setLoopName": {
        "variables": ["population", "births"],
        "name": "Growth Loop",
        "description": "More population leads to more births, which increases population"
      }
    }
  ]
}
```

The `variables` field lists the variable names that form the loop (order does not matter -- the engine matches by set membership). After naming, the loop's `name` field has the assigned name.

## Errors

ReadModel may return an `errors` array with compilation diagnostics when the model has problems:

```json
{
  "errors": [
    {
      "code": "unknown_dependency",
      "message": "error in model 'main' variable 'flow1': unknown_dependency",
      "modelName": "main",
      "variableName": "flow1",
      "kind": "variable"
    }
  ]
}
```

Fields: `code` (machine-readable error code), `message` (human-readable description), `variableName` (which variable has the error, if applicable), `modelName`, and `kind` (one of: "project", "model", "variable", "units", "simulation").

EditModel rejects edits that introduce new compilation errors -- the response will contain an error with the diagnostics so you can fix and retry.

## Simulation and advanced analysis with pysimlin

For running simulations, parameter sweeps, scenario analysis, and detailed loop dominance analysis beyond what the MCP tools provide, use the pysimlin Python package:

```
pip install pysimlin=={PYSIMLIN_VERSION}
```

pysimlin provides a full simulation API with pandas DataFrame results, parameter overrides, and programmatic access to loop importance time series. See the skill resources (`simlin://skills/pysimlin-basics`, `simlin://skills/scenario-analysis`, `simlin://skills/loop-dominance`) for detailed usage guides.

Imported in Python as `simlin`:

```python
import simlin

model = simlin.load("population.stmx")
run = model.run()
print(run.results["population"].iloc[-1])
```

The server also exposes skill resources around how to use the Python library:

- `simlin://skills/pysimlin-basics` -- Loading models, simulation, DataFrame access
- `simlin://skills/scenario-analysis` -- Parameter sweeps and intervention analysis
- `simlin://skills/loop-dominance` -- Feedback loop analysis and visualization
- `simlin://skills/vensim-equation-syntax` -- Vensim-to-XMILE function mapping
