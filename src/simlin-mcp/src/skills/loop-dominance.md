# Loop Dominance Analysis

Simlin uses the Loops That Matter (LTM) algorithm to identify which feedback loops drive model behavior over time. Any run has them: they are worked out when you first ask for `run.loops` or `run.dominant_periods`.

> **Prerequisites:** Install the Python package with `pip install pysimlin` (see the `simlin://skills/pysimlin-basics` resource for full setup details). The Python module is imported as `simlin`.

## Getting Loops from a Run

```python
import simlin

model = simlin.load("predator_prey.stmx")
run = model.base_case
```

`run.loops` is a tuple of `Loop` objects, each with behavioral data:

```python
for loop in run.loops:
    print(f"{loop.id} ({loop.polarity}): {loop.variables}")
    print(f"  average importance: {loop.average_importance()}")
    print(f"  max importance: {loop.max_importance()}")
```

### Loop Properties

Each `Loop` has:

- `id` -- Loop identifier string (e.g., `"r1"`, `"b2"`, `"u3"`). The letter is what the loop was in this run: reinforcing, balancing or undetermined. The number is the loop's own in every run of the model, so `r1` in one run and `b1` in another are one loop, unless the ids in `model.loops` begin with `s`: that is a model with more loops than can be listed, which has them numbered anew in each run, by how much they mattered; compare those by `variables`
- `variables` -- Tuple of variable names forming the loop. The loops that the elements of an array have alike are one loop, by the names without elements
- `elements` -- For such a loop, a tuple of each element's by itself (`"r1[north]"`), the most important first, each a `Loop` with a polarity, a score and an importance of its own; empty otherwise. `loop_count` is how many it stands for
- `polarity` -- One of five `LoopPolarity` variants:
  - `LoopPolarity.REINFORCING` -- every loop-score sample is positive (R)
  - `LoopPolarity.BALANCING` -- every loop-score sample is negative (B)
  - `LoopPolarity.MOSTLY_REINFORCING` -- mixed signs but reinforcing dominates with confidence at or above the 0.99 threshold from Schoenberg & Eberlein (2020) (Rux)
  - `LoopPolarity.MOSTLY_BALANCING` -- mixed signs but balancing dominates above the same threshold (Bux)
  - `LoopPolarity.UNDETERMINED` -- mixed signs with neither side dominant enough to clear the threshold (U)

  `Run.loops` can return any of the five; `Model.loops` reports the sign that the equations settle whatever a run does, and where they settle none the one that its links have all through a run of the model with its own values, so never the `MOSTLY_*` variants.
- `behavior_time_series` -- NumPy array of signed relative loop scores in `[-1, 1]` per timestep (`None` for structural loops from `Model.loops`). Each value is the loop's share of its cycle partition's total absolute loop score, sign preserved (a balancing loop reads negative), so `abs(...)` is comparable across loops. It is `None` in a run too for a loop that has no score

- `not_scored` -- Why the loop has no score in any run, such as `"passes a leak"`, or `None` for one that has. The method has no rule for what leaks from a conveyor, nor for what changes how one carries, such as its transit time. What such a loop did is not known, and the shares are of what the others did, which `run.analysis.note` says

### Importance Methods

- `loop.average_importance()` -- Mean of absolute behavior_time_series values. Returns `None` if no behavioral data, so rank loops by `loop.average_importance() or 0`.
- `loop.max_importance()` -- Maximum of absolute behavior_time_series values. Returns `None` if no behavioral data.
- `loop.contains_variable(name)` -- Check if a variable participates in this loop.

## Dominant Periods

`run.dominant_periods` identifies contiguous time intervals where specific loops dominate. Dominance is computed per cycle partition -- a loop's importance is its share *within* its partition, so loops only compete with partition-mates -- and the tuple carries one period timeline per partition:

```python
for period in run.dominant_periods:
    print(
        f"t=[{period.start_time}, {period.end_time}] p{period.partition}: "
        f"loops={period.dominant_loops}"
    )
```

Each `DominantPeriod` has:

- `dominant_loops` -- Tuple of loop ID strings that dominate during this period
- `start_time` -- Period start time
- `end_time` -- Period end time
- `partition` -- Which cycle partition this period describes (the same index space as `Loop.partition`); a loop alone in its partition is trivially always-dominant there, so lead with partitions holding more than one loop
- `elements_differ` -- Which loop led in which elements of an array (`"r1 in north; b2 in south"`), where they were not led by the same one: `dominant_loops` is then what leads on average, which may be true of none of them. `None` otherwise
- `duration()` -- Returns `end_time - start_time`
- `contains_loop(loop_id)` -- Check if a specific loop dominates during this period

Where the elements of an array meet in a total (a `SUM` that every element reads), no loop leads and the partition has no periods: each element's loop is a small part of what limits them all.

## Plotting Importance Over Time

```python
import matplotlib.pyplot as plt
import numpy as np

model = simlin.load("model.stmx")
run = model.base_case
time = run.results.index.values

fig, (ax1, ax2) = plt.subplots(2, 1, figsize=(10, 8), sharex=True)

# Plot a key stock variable
ax1.plot(time, run.results["population"], color="black")
ax1.set_ylabel("Population")
ax1.set_title("Model Behavior and Loop Dominance")

# Plot importance time series for each loop
for loop in run.loops:
    if loop.behavior_time_series is not None:
        label = f"{loop.id} ({loop.polarity})"
        ax2.plot(time, loop.behavior_time_series, label=label)

ax2.set_ylabel("Loop Importance")
ax2.set_xlabel("Time")
ax2.legend()
plt.tight_layout()
plt.savefig("loop_dominance.png")
```

## Annotating Dominant Periods

Shade the plot background to show which loops dominate in each period:

```python
colors = {"r1": "lightcoral", "b2": "lightblue", "b3": "lightgreen"}

fig, ax = plt.subplots(figsize=(10, 4))
ax.plot(time, run.results["population"])

for period in run.dominant_periods:
    loop_ids = ", ".join(period.dominant_loops)
    color = colors.get(period.dominant_loops[0], "lightyellow")
    ax.axvspan(
        period.start_time,
        period.end_time,
        alpha=0.3,
        color=color,
        label=loop_ids,
    )

ax.set_xlabel("Time")
ax.set_ylabel("Population")
ax.legend()
plt.savefig("dominant_periods.png")
```

## Structural Loops (Without Simulation)

`model.loops` returns structural feedback loops without behavioral data:

```python
for loop in model.loops:
    print(f"{loop.id} ({loop.polarity}): {' -> '.join(loop.variables)}")
    # loop.behavior_time_series is None
    # loop.average_importance() returns None
```

## Large Models

`run.loops` has some 200 loops at most: the leading loops of every partition and step and the most important of the others. `run.analysis` says how that list was made:

- `run.analysis.complete` -- `False` when loops were left out; a loop missing from the list is then not evidence that the model lacks it
- `run.analysis.total` -- how many loops there are ("200 of 2592 loops"), or `None` when there were too many to count them
- `run.analysis.note` -- says that no loop was active, as in a model at rest; the loops are then those of the model's equations, with no scores. Start it away from rest, or disturb it with a `STEP` or a `PULSE`, to see which lead
- `run.analysis.scored_every` -- more than 1 when a long run was scored at the first of every so many steps; a lead then changes hands no nearer than that

## Finding the Most Important Loop

```python
if run.loops:
    most_important = max(
        run.loops,
        key=lambda l: l.average_importance() or 0,
    )
    print(f"Most important loop: {most_important.id}")
    print(f"Variables: {most_important.variables}")
```
