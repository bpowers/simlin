# Conveyors

What a conveyor does in Simlin, where each rule is from, and what is not settled.
The code is simlin-compiler's: `belt.rs` has what is on a conveyor and how it moves, and `lower/conveyor.rs` everything else, as equations.
Both cite these sources where they use them, and `src/simlin-compiler/src/tests/conveyors.rs` holds each rule in a line or two.
`tests/rides.rs` beside it is a conveyor by these rules alone, which shares nothing with the crate, and random models are held to it.

**Sources.**

- XMILE 1.0 (`docs/reference/xmile-v1.0.html`), sections 3.7.2, 4.2, 4.2.1 and 4.3: what a file has, and what it means in outline.
- isee's help pages, for what happens in a time step; the code cites them by these titles:
  - ["Traditional Conveyor Computation"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/TraditionalConveyors.htm)
  - ["Spreading Conveyor Inputs"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/SpreadingConveyorInputs.htm)
  - ["Equation Tab"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/01-ObjectsAndProperties/01-BuildingBlocks/07-SharedProperties/Equation_tab.htm)
  - ["FIFO Conveyor Computation"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/FIFOConveyors.htm)
  - ["Initializing Discrete Stocks"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/InitializingDiscreteStocks.htm)
  - ["Flow prioritization"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/Flow_prioritization.htm)
  - ["Graphical builtins"](https://www.iseesystems.com/resources/help/v3/Content/08-Reference/07-Builtins/Graphical_builtins.htm), for `LOOKUPMEAN`
- `test/conveyors/depreciate.stmx`, the one real model with a recorded run.

**Where XMILE and Stella differ, Stella is right.**
Real models were made with it, and XMILE describes it.
Where a page of isee's contradicts another, or says nothing, the code says so beside what it does; [what is not settled](#what-is-not-settled) has the list.

## What it is

A conveyor is a stock whose contents ride for a time, the transit time, and then leave.
On the way some may leak.

- What is on it is a row of slats, one for each time step until its material leaves.
  A transit time that is no whole number of steps is rounded to one, half a step or more up, with a warning; there is always one slat.
- Material rides as long as the transit time was when it entered.
  So where the transit time falls, what enters later may leave first, and what lands on the same slat leaves together.
  Until then each leaks as it would by itself: what is on one slat by rides of two lengths is two lots.
  Stella's other kind, the FIFO conveyor, is not simulated.
- The conveyor's value is all that is on it.

In each time step:

1. **What leaks** is taken from the slats where each leak has its zone, by the leaks in their order.
2. **What is left on the first slat flows out**, and every other slat goes one nearer the exit.
3. **What flows in** is put on the slat that is a transit time from the exit, or spread along the belt.

What leaves in a step is known before what enters, so what leaves makes room, and conveyors in a chain or a ring do not wait for each other.
All of it is in amounts and a flow is its amount over the time step, so what one conveyor lets go is to the last bit what the next takes in.

An equation reads a conveyor and its flows like any other stock and flow, in the same step.
Conveyors work in modules, in functions and in arrays, each element being a conveyor by itself.

A model with a conveyor runs by Euler's method, and is refused under another.

## What a file has

```xml
<stock name="Students">
  <eqn>1000</eqn>
  <inflow>matriculating</inflow>
  <outflow>graduating</outflow>
  <outflow>attriting</outflow>
  <conveyor discrete="false" exponential_leak="false">
    <len>4</len>
    <capacity>1200</capacity>
    <in_limit>500</in_limit>
    <sample>TIME &lt; 3</sample>
    <arrest>0</arrest>
  </conveyor>
</stock>
<flow name="attriting" leak_start="0" leak_end="0.25">
  <eqn>0.1</eqn>
  <leak/>
  <leak_integers/>
</flow>
```

| Option | Default | What it does |
|---|---|---|
| `<len>` | none: it has to be there | The transit time, an equation. |
| `<capacity>` | `INF` | The most there may be on it. |
| `<in_limit>` | `INF` | The most that may enter in a unit of time. |
| `<sample>` | always | While it is false, what enters rides as long as when it was last true. |
| `<arrest>` | never | While it is true, nothing enters, moves, leaks or leaves. |
| `discrete` | false | What enters does so in whole units. |
| `exponential_leak` | false | Leaks take a share of what is there, and not of what came in. |
| `batch_integrity`, `one_at_a_time` | false, true | How a queue delivers to it, which is not simulated. |

- **The outflow that is no leak** has no equation; one that it has is kept and saved, and nothing reads it.
  Stella writes a `0` there.
  A conveyor has one such outflow: with none, or with two, it is refused.
  XMILE has every outflow after the first for a leak, marked or not, but Stella marks each leak, so an unmarked one is more likely a slip.
- **A leak's fraction** is its `<leak>`, or else the flow's own equation, which is where Stella has it.
  A leak with neither is refused: it "does not yet simulate" (XMILE 4.3).
- `<non_negative/>` on a conveyor's flows changes nothing, and is kept.
- The header option `<uses_conveyor/>` is written where a model has a conveyor, and changes nothing where it is read, whether as that, as `<uses_conveyors/>` (an example in the specification) or as an attribute, `uses_conveyor=""` (Stella): the block on the stock says it all.
- isee's `isee:spreadflow` and `<isee:distrib_eq>`, on an inflow, are read and written.
- **An option that we do not have** is kept with the conveyor (`datamodel::Conveyor::other_options`) and saved, and a model whose numbers it may change is refused with its name.
  The one that is known from a file is `force_leak_fraction`, which by its name is isee's "Leak same fraction for all durations"; that says something only where an inflow is spread, so `depreciate.stmx`, which has it, runs.
  How Stella writes "FIFO" and "Ignore losses from earlier leak zones" is not known.
  An option that its file has as `isee:fifo` is kept and saved as that.
  The second can be set in Simlin's own formats (`ignore_earlier_zone_losses`), and is lost in an XMILE file, which the check of a save says.
- **Of an arrayed conveyor** each option is one equation, over the conveyor's dimensions.
  XMILE lets an `<element>` have a transit time of its own; what is there is not kept, which the list of what a file has that is not kept says.
  An arrayed variable that `<len>` names does the same.

## What flows in

- Nothing flows in backwards, and an inflow that is not a number brings nothing.
- **An inflow that is an input of its model** has to be what it is outside, where it goes on as it was.
  So it is refused where the conveyor may hold some of it back, by a capacity, a limit, an arrest or as a discrete one: that would be lost.
  Put those on a conveyor outside, or let the module have the stock that the flow leaves.
- **Room** is the capacity less what is on it, plus what leaves in this step, by leaks too ("Flow prioritization").
  Inflows are served in the order that the stock lists them, while there is room and the limit is not reached.
  What a flow does not bring stays in the stock that it comes from, and whatever reads the flow reads what it brought.
- **What another conveyor delivers is never turned away**, by a capacity or by a limit, though it takes up room.
  isee's pages differ on it: "the conveyor itself determines the value of the outflow", so that it cannot be connected to what would constrain it ("Traditional Conveyor Computation"), and the two options are not available on a conveyor that another one feeds ("Flow prioritization", "Equation Tab").
  XMILE has no such rule, so a file can have both.
  For the same reason a conveyor that another one feeds cannot be arrested, as in Stella.
- **A discrete conveyor** takes whole units.
  Of each inflow, what is short of a unit is remembered, and enters with what makes it whole.
  Ten tenths are a unit, though their sum is less by the last bit.
  Its limit is for a unit of time: all of it may enter in one step, and then no more until the next unit begins.

**Where it lands**, by `isee:spreadflow`:

| | |
|---|---|
| `beginning`, or nothing | Where material enters. |
| `even` | The same on every slat. |
| `dest` | As what is there already is spread; where nothing is there, where material enters. |
| `dist` | By the table of the variable that `<isee:distrib_eq>` names, over how long material has to go, as a part of the whole ride. |
| `source` | Where the conveyor that it leaks from had it: only for a leak of a conveyor. |

**By `source`, what leaks goes on beside what it leaked from**, with no delay, where both conveyors have the same constant transit time and the leak is an exponential one of the whole way ("Spreading Conveyor Inputs").
Who enters the first conveyor together leaves together, by whichever way: what leaks from the last slat leaves the second conveyor in the same step.
The same constant is one number that both have, or one variable that is a number.
Else it lands as far along the second as it was on the first, a step later, and so it does in the whole model where something would have to wait for itself, such as a leak's fraction that depends on what leaves the second conveyor.
In `test/conveyors/covid19_severity.stmx`, where a stay is of 8 to 28 steps, a step more on each conveyor makes the number of those who were tested early a tenth more at its peak.

A table's x is the time to go, 0 at the exit.
isee's page has it both ways: a worked example says "the last value comes out soonest", and its formula for the transit time that gives a mean ride, `average_delay/LOOKUPMEAN(profile)`, holds only if x is the delay.
The one real model that uses a table (`test/conveyors/sir_social_distancing_mixnot.stmx`) has that formula, and gets the mean ride that it asks for.

## What leaks

A leak has a zone, a part of the way from where material enters (0) to the exit (1), and leaks nowhere else.
It leaks from the slats whose middles are in its zone.
A zone that is too narrow for the middle of any has the slat that its own middle is on, so that its fraction leaks all the same.
isee's pages do not say which slat that is, but that it leaks: "the total amount leaked doesn't change with the length of the leakage zone" of a linear one, and "to have the leakage occur at the end of the conveyor", start it at 99% ("Equation Tab").

- **A linear leak's** fraction is of what comes in: over its zone it takes that much of it, the same in each step.
  The fraction is read at each step.
  The zone and the share are by the transit time that material had when it entered, whatever that is later.
- Where one leak's zone begins after another's, its fraction is of what is left there, or of what came in if the conveyor ignores earlier losses.
- **An exponential leak** takes its fraction of what is there in each unit of time.
  Its zone is a part of the belt as long as that is now.
- Of a slat with too little for all, linear leaks take in their order and exponential ones share.
  A slat that is emptied is empty: nothing of what was on it goes on leaking.
- Leaks whose fractions come to more than 1 are told of, where they are numbers.
- **A leak of whole units** (`<leak_integers/>`) adds up what is due and lets it go a unit at a time, from the slats nearest the exit.
  isee's pages differ on it: "accumulated until it exceeds 1, then one unit of material is leaked" ("Traditional Conveyor Computation"), as here, or "round leakage flow to the nearest integer value" ("Equation Tab"), by which a leak of less than half a unit a step would never leak.
- **A fraction outside 0 to 1 counts as the nearer of the two** ("Equation Tab"), one that is for a unit of time as well, and one that is not a number counts as 0.
  A rate of 2 a year is something a person may mean, so a number outside is told of.

A slat with 10 on it and 0.5 a step to leak in 10 steps ends with nothing, and not with what rounding leaves: later material that is spread as what is there would follow it.

## What it starts with

- **An amount** is laid out as it would lie had the same been coming in for long: with no leak evenly, and else less toward the exit.
  With a leak of whole units each slat then has a whole number of them, and what is left over is on the first to leave.
  On a discrete conveyor each unit of time's material is together at that unit's start.
- **An amount above the capacity** is an error where both are numbers, and else it is as much as the capacity ("Initializing Discrete Stocks").
  A list stays as it is: that is said of amounts.
- **A list**, `4, 8`, is what leaves in each unit of time, spread over the slats of that unit.
  The last goes on where the ride is longer.
  More than there are units of time are an error where the transit time is a number, and else the rest are left out ("Initializing Discrete Stocks").
  An entry can be any equation, and an element of an array can have a list of its own.

## What can be read

`belt[n]` is what the nth slat from the exit holds, and not a number where there is none.
`SUM`, `MEAN`, `MIN`, `MAX`, `STDDEV`, `PROD` and `SIZE` of a conveyor are of its slats (XMILE 3.7.1), so `SUM(belt)` is `belt`.
Of an array of conveyors they are of the elements where it says so, `MAX(belt[*])`, and of one element's slats where it names one, `MAX(belt[north])`; `MAX(belt)` by itself could be either and is refused, but for `SUM`, which is the same both ways.

## Its loops

The method has what a conveyor does to a change "as if it were the eventual response", as if all that is on it were mixed ([the method](/docs/reference/ltm--loops-that-matter.md), section 7.2).
So a conveyor is a stock like any other, which its net flow changes, and what is on it moves what leaves at its end by the one over the transit time.
The effect has its sign and its size when what leaves does change, which can be a transit time after what caused it.
A capacity and an inflow limit are parts of the inflows' equations, and the loops that they make are scored as any are.
On a conveyor that is full as much comes on as leaves, so what is on it does not change and no loop acts through it.

The paper has no rule for the rest: for what leaks, for what one slat holds or the least, the most and the mean of them, and for what changes the way that material rides, which is a transit time, `sample`, `arrest` and a leak's fraction.
A loop that passes one of these is listed, with its sign where it has one, and says why it has no score: it "passes a leak" (`simlin_engine::loops::LoopSummary::not_scored`).
What it did in a run is not known, and the shares of its partition are of what the other loops did, which is said where they are shown (`LoopAnalysis::note`).

## When a run stops

A run stops where a conveyor comes to something that has no meaning, or that would never end.
It says which conveyor, when, and what the number is, `belt: at time 6.5 the transit time is 0, and it has to be more than 0`, and has the rows up to then.
Where the conveyor's model is used more than once it says in which use: `in 'north', at time 6.5 ...`.

- **The transit time** is not above 0, or is not a number, or is more than a million steps.
  One that is not heeded, since `sample` is false or the conveyor is arrested, stops nothing.
- **There is no room**: the belts would together, and with the lines of `DELAY`, hold more numbers than a run may.
- **It would take too long**: what is on the belts, moved along in every step of the run, would be more numbers than a run may move, 1e10 (`Limits::moved`), which is a quarter of a minute at most.
- **It starts with less than nothing.**
  isee's pages say nothing of a conveyor that does, and each other rule would then have to say what a leak of less than nothing is.
- **An inflow that is an input of its model is less than nothing.**
  Outside it flows that way.

## Units

The conveyor has the units of what is on it; its flows, a leak too, have those per unit of time.
The transit time is a time, the capacity has the conveyor's units and the limit those of a flow.
A linear leak's fraction has no units, and an exponential one's is per unit of time.

## What is not settled

What each of these does in Stella is unverified.
A person with Stella could settle them with a small model each.

- Which slats a leak of whole units takes from.
- How a discrete conveyor's first contents become whole: isee's pages and XMILE have three accounts.
- Which slat a leak is on whose zone is too narrow for the middle of any.
- What `dest` does as a conveyor shortens.
- That an arrayed flow of conveyors is summed where it joins a stock that is not arrayed, as in `test/conveyors/covid19_severity.stmx`: nothing says so, but nothing else keeps what flows.
- The order in which inflows are served where the equation of one reads another.
  They are served as the stock lists them, and in Stella "the prioritization is altered to reflect dependency relationships among inflows to a given conveyor" ("Flow prioritization"), which does not say how.
- That what comes on by `source` between two conveyors of one transit time is there in the same step: "no delay is introduced" ("Spreading Conveyor Inputs").
  The numbers of `test/conveyors/covid19_severity.stmx` rest on that sentence, and a run of it from Stella would settle it: `tested_asymptomatic_contagious[moderate]` is at its most 184.85 at time 74, and would be 206.33 at 74.25 were it a step late.
- Whether what comes on by `source` with no delay also leaks from the second conveyor in that step: it does not here, as nothing that enters does.

## Where the bytecode VM differs

The older engine's conveyors (`src/simlin-engine/src/conveyor*.rs`) run no model for a host.
`src/simlin-tests/tests/integration/conveyors.rs` compares random models on both, and its `Cause` lists what they differ by, each with why.
It also refuses what this does not: a conveyor in a module, an equation that reads what leaves one, and inflows to a limit that something else reads.
Generated WebAssembly is made of that engine's bytecode, so a model with a conveyor is not made into WebAssembly.
