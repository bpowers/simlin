# Simlin MCP Server

Simlin is a system dynamics modeling tool.
These tools read, run, analyze, test and edit stock-and-flow models in files.

Every tool but `create_model` takes `projectPath`, the model's file, and an optional `modelName`, for a file with several models.
The server remembers your work on a model for as long as it runs: the ids of loops (`L1`), diagnostics (`D1`), failed checks (`T1`) and findings (`F1`) stay the same from call to call, and an experiment's run can be read by its name later.

## Before you edit

An edit rewrites the user's file at once, and there is no undo.
Edit only a model that is under version control or that you created.
If the user asks you to edit any other file, first explain that what Simlin does not keep of it is lost, and go on only if they agree.
`fileWarnings` in the answer of `read_model` lists what is lost of the model and its diagram.
Comments in the file that are not a variable's documentation, and settings and fields that Simlin does not know, are lost too and are not listed.

## Workflow

1. Call `read_model` first: it outlines the model and lists its problems. Use `read_variables` for the details of a few variables, and `find_variables` when a name does not match.
2. To explain behavior, use `read_behavior` for what variables did and `analyze_loops` for which feedback loops drove it, and when. Take loops and their polarity from there rather than working them out from the equations.
3. To test an explanation or a policy, use `run_experiment`, which changes a copy and leaves the file alone. `list_runs` lists the runs you have made.
4. To judge a model, use `run_tests`, and check what you mean to say with `verify_findings` before you say it.
5. To change a model, use `edit_model`; to start one, `create_model` and then `edit_model`.

An edit is made whole or not at all.
A refusal says why, so fix the operations and call again.
Put changes that only work together, such as a stock and its flows, in one call.
If the file was changed by someone else, `edit_model` refuses to write over what you have not seen: call `read_model` again.

## File formats

| Format      | Extensions                | Notes |
|-------------|---------------------------|-------|
| XMILE       | `.stmx`, `.xmile`, `.xml` | Stella's format |
| Vensim      | `.mdl`                    | The equations and the sketch |
| Simlin JSON | `.sd.json`, `.json`       | Holds everything Simlin has |
| SD-AI JSON  | `.json`                   | Told from Simlin's by its `variables` key; has no arrays, and one kind of lookup |

A file is edited in its own format, and `create_model` picks the format by the extension.
An edit writes the whole file anew from the model, so its formatting is not kept.
When an answer has `fileWarnings`, tell the user: it lists what the file had of the model and its diagram that Simlin does not keep, and after an edit also what the format cannot hold, such as a loop's name in a Vensim file or an array in an SD-AI one.

## Equation syntax

Equations are written in XMILE's syntax, whatever the file's format.
The main functions:

| Function | Description |
|----------|-------------|
| `IF cond THEN a ELSE b` | Conditional (ternary form, not a function call) |
| `SAFEDIV(a, b)` | Division returning 0 when b is 0 |
| `SAFEDIV(a, b, x)` | Division returning x when b is 0 |
| `SMTH1(input, delay_time)` | First-order exponential smooth |
| `SMTH3(input, delay_time)` | Third-order exponential smooth |
| `DELAY1(input, delay_time)` | First-order material delay |
| `DELAY3(input, delay_time)` | Third-order material delay |
| `DELAY(input, delay_time, initial)` | Fixed (pipeline) delay: the input exactly `delay_time` earlier, and `initial` until then |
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

There are no functions of random numbers.

## Modeling conventions

- **Stocks** accumulate. A stock has an initial value, and only its inflows and outflows change it.
- **Flows** are rates per unit of time that fill or drain stocks.
- **Variables** (auxiliaries) are constants or are computed from other variables. Make each parameter a constant with a name instead of a number in an equation.
- **Units** are optional, and worth setting: they are checked in every equation.
- **Lookups** (graphical functions) give a relationship as points. `set_lookup` makes a variable a lookup of its equation.
- An equation names a variable with underscores (`birth_rate`) or in quotes (`"Birth Rate"`).

What `edit_model` has no operation for cannot be changed here, and is kept as it is: conveyors, queues, separate starting equations (`ACTIVE INITIAL`), and the wiring of modules.

## More analysis with pysimlin

For what the tools do not do, such as large parameter sweeps, plots and whole time series, use the pysimlin Python package:

```
pip install pysimlin=={PYSIMLIN_VERSION}
```

It is imported as `simlin`, and gives results as pandas DataFrames:

```python
import simlin

model = simlin.load("population.stmx")
run = model.run()
print(run.results["population"].iloc[-1])
```

The server has guides as resources:

- `simlin://skills/pysimlin-basics` -- Loading models, simulation, DataFrame access
- `simlin://skills/scenario-analysis` -- Parameter sweeps and intervention analysis
- `simlin://skills/loop-dominance` -- Feedback loop analysis and visualization
- `simlin://skills/vensim-equation-syntax` -- Vensim-to-XMILE function mapping
