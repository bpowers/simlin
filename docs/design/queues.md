# Queues

A queue is a stock of XMILE's (1.0, sections 3.7.3 and 4.2) that keeps what entered it in batches and lets the oldest go first.
Simlin opens, shows, edits and saves one, and does not simulate it.

A model with a queue, or with a flow that is marked as a queue's overflow, is refused when it is run, in the variable that has it: `queues are opened and saved, but not simulated`.
That is said in one place, `not_run` in `src/simlin-engine/src/simulation/project.rs`, and its code is `ErrorCode::NotSimulated`.
It is not a fault of the model, so no edit is refused for it.

**Why.**
No model is known that has one.
What the bytecode VM does for a queue (`src/simlin-engine/src/queue*.rs`, which no host runs a model by) is not what isee says that Stella does, as [below](#what-isee-says-of-them).
To simulate one takes the answers of someone who has Stella, or a real model with a recorded run.

## What a file has

```xml
<stock name="waiting">
  <eqn>0</eqn>
  <inflow>arrivals</inflow>
  <outflow>into_service</outflow>
  <outflow>balking</outflow>
  <queue/>
</stock>
<flow name="balking"><eqn>0</eqn><overflow/></flow>
```

- `<queue/>` has no options.
- The order of the outflows is their priority, and is kept by every edit.
  Any but the first may be marked `<overflow/>`.
- A queue's outflow is to have no equation (XMILE 4.3).
  One that it has is kept and saved, and nothing reads it.
- The header option `<uses_queue/>` is written where a model has a queue, with `overflow="true"` where a flow is an overflow, and never read.
- A conveyor's `batch_integrity` and `one_at_a_time` say how it takes from a queue that feeds it.
  They are read and saved, and change nothing.

## What isee says of them

For whoever simulates them, and where the bytecode VM does something else.
The pages are ["Queue Computation"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/Queues.htm), ["Flow prioritization"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/Flow_prioritization.htm), ["Equation Tab"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/01-ObjectsAndProperties/01-BuildingBlocks/07-SharedProperties/Equation_tab.htm) and ["Initializing Discrete Stocks"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/InitializingDiscreteStocks.htm).

| | isee, or XMILE | The bytecode VM |
|---|---|---|
| An overflow while a flow before it moves something | "As long as at least one of the prior flows processes material ... an overflow will always be 0" | It takes what the first was refused |
| An overflow to a stock or a cloud | It drains the whole queue (XMILE 3.7.3) | It takes what the first was refused |
| Several inflows in one step | "Each nonzero inflow will deliver a batch", the highest priority first | They make one batch |
| A queue that feeds a queue | One batch in each step | All of it |
| Several queues that feed one conveyor, with `one_at_a_time` | One batch from one of them in each step | One from each |
| What a queue starts with | A list gives its batches | A list is refused |
| What enters and leaves in one step | It may, as here; where an inflow waits for an outflow, a step later | It may, and such a model is refused |
