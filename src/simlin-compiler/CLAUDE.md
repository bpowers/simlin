# simlin-compiler

A system dynamics compiler that does its work in one batch, and the machine that runs what it makes.
It depends on [simlin-base](/src/simlin-base/CLAUDE.md) alone, has no unsafe code, and reads no files: a host gives it a project as plain data (`project.rs`) and gets back a compiled project, everything there is to say of it (`check`), and what each variable reads (`reads`).
[simlin-engine](/src/simlin-engine/CLAUDE.md) is what the products compile and run with, and the one place that uses this crate.
The root `CLAUDE.md` holds the development rules; this file is a map of where functionality lives (paths are relative to this crate's `src/`) and of the standing invariants code in this crate keeps.

## The stages

- What it reads a project by is simlin-base's: the grammar of equations (`parse`), which it goes through once for each text, the symbol each name has (`names`), the functions (`function`), and how dimensions go together (`dimensions`).
  `names.rs` here has the names of the variables that nobody wrote.
- `lower/`: the project to one flat list of arrayed variables with their equations as expressions (`ir.rs`).
  - `models.rs` reads each model once; `expand.rs` makes the variables of each use of one: the model that runs, its modules, and each call of a function that is a model.
    `library.rs` has the functions that are models without a project's having them (`TREND`, `SMTHN`, ...).
  - `notes.rs` has what is to be said of a variable as it is written, whether or not anything uses it: a flow listed twice, an equation for no element, an element without one, an equation still to be written.
  - `reads.rs` is what reads what, as the person wrote it: before modules and functions are expanded, and of an equation that is wrong too.
  - `equation.rs` is a variable's clauses, `expression.rs` a tree, `reference.rs` which elements a reference reads, `array.rs` what has a variable made for it: `PREVIOUS`, `INIT`, `DELAY`, a lookup in a table that is picked as the model runs, and the functions that give arrays.
  - `conveyor.rs` writes the equations of a conveyor and of its flows (below).
- `order.rs`: what is computed when, and in what order, taking apart the equations of variables whose elements wait for each other; `arrange.rs` then keeps such arrays with that dimension first.
- `share.rs`, `emit/`: the ordered equations to a `program.rs`: values that are wanted twice are worked out once, equations for elements in one form together (`alike.rs`), and large reductions a position at a time (`large.rs`).
- `machine.rs`: runs a program's instructions over one memory of numbers.
- `run.rs`: the one run loop, which can stop at any step, be read and given other numbers, and go on.
  Running to the end is that loop with no step to stop at.
  A `History` is what a run was made from and every number it was given, enough to make it again.
- `loops/`: the feedback loops of a run, which it is asked for after it is made ("Loops" below).
- `wasm/`: WebAssembly that does what the machine does at each step, for a host that is itself WebAssembly ("Generated code" below).
- `meaning.rs`: what the equations of a variable come to once they are lowered, as a text that two spellings of one equation share, for a host that compares two projects.

## Conveyors

A conveyor is one state that the machine keeps, its belt (`belt.rs`: the lots of material on it, each by how many steps it has still to ride), one operation that asks something of a belt (`Op::Belt`), and otherwise equations like any other (`lower/conveyor.rs`).

- The conveyor itself is a variable that is what its belt holds, and the belt is a variable of a class of its own (`Class::Belt`), which is worked out at the end of a step like any other state.
  So whatever reads a conveyor or one of its flows is put in order like any other equation, and conveyors that feed each other need no order among them.
- What an equation asks of a belt never changes it.
  The next belt is made beside the one that is, and they change places when every one has been made.
- Everything is in amounts and not in rates, and a flow is what it moves in a step over the time step: whole units stay whole at any time step, and what one conveyor lets go is what the next takes in.
- What enters is never less than nothing, and what may enter is worked out before it does (`Lower::inflows`); a belt takes what it is given.
  What comes in by a port of its model has to be what it is outside, so where a conveyor may hold it back it is refused (`refuse_ports`).
- What a belt cannot go on from stops the run (`belt::Why`, `Run::stopped`), which is the one way in which a run ends before its last step: the rows up to then are there, and `Compiled::why_stopped` has a sentence for each.
- What an isee page says is cited beside the code that does it, by the title of the page; where the pages contradict each other, or say nothing, that says so.
- What Stella has and this does not is refused with a sentence, never left out.

`docs/design/conveyors.md` has what a conveyor does in prose, and `tests/conveyors.rs` holds it to that in a few lines each.
`tests/rides.rs` is a conveyor by those rules alone, for `tests/reader.rs`, and `tests/many_conveyors.rs` holds random models to it, a hundred in the suite and 100,000 as a gate.
There is no list of what the two may differ by: where they do, one of them is wrong.

## Units

`units/` checks the flat list as it is lowered, before `order.rs` takes equations apart, and whether the project runs or not.
`check` compiles and checks units in one go, `check_units` is for a host that wants no program, and a `UnitReader` reads texts of units by what a project declares.

- `define.rs` is what names of units mean and how a text of them is read; `algebra.rs` is the arithmetic, each different unit a number.
- `check.rs` walks each equation once and claims that two units are equal wherever the language wants them to be.
  This is the one place that has the rules.
- `solve.rs` finds the units that nobody gave, and the claims that are false.
  What is blamed for a contradiction is what is looked at last, so the order (`turn`) is a decision: a variable's own equation first, a function or a module by itself before what it is given, stocks and flows, and then uses.
- `tell.rs` puts what is false into words, of the variable that a person wrote and where in its text it is.

What holds there:

- **Units that a person gives are never worked out.**
  A mistake is found at the equation that contradicts them.
- **A number has the units that are wanted of it**, and a variable that says it is dimensionless does not.
- **A model that gives no units is not checked**, and nor is a function by itself: only as it is called.
- **One equation that is wrong takes away what is said of its own units, and no more.**
  A stock keeps its flows whatever is wrong with it (`Checker::flows_of`).
- **What is right by how it is made is never told of** (`units/made_right.rs`: random models that are put together to have the units they say, any of them left out).
  When a rule is added, add it to the generator there.
- **One mistake is told once**, however many calls and uses of a model have it, and two are two: an element's own equation that is wrong has a finding of its own.
  A part that is told to be wrong has the unit `ANY`, which agrees with whatever it is a part of; so has a product of more than `MOST` different units.
- **The branch of an `IF` that is never taken is checked too**, since a person turns a part of a model off that way.
  It is no part of the equation (`Exprs::passed_over`), so the machine does not have it.

## What holds

- **Nothing runs that is refused, and nothing runs in silence.**
  Where a meaning is not settled the answer is a refusal that says so, never a number.
  What a model that runs has wrong all the same is a warning (`FindingKind::is_warning`): a read past the end of a dimension at every time or a lookup in an element's table without points (`lower/past_end.rs`), a function of an array that goes along none, as `SUM(pop)` in an equation over what `pop` is over (`Lower::warn_of_one`), a connection of a module to no port, and what `lower/notes.rs` has.
- **An element's name alone has a meaning only where it can have one.**
  In a subscript it is an element of the dimension there; in what is worked out for one it is its number, and refused where that is not the same on the whole of that dimension or on one named beside it.
  Anywhere else it is written with its dimension, `Region.north`.
- **All there is to say is said in one go.**
  `check` looks at every model of a project, those that the main model does not use by themselves, and goes on past a fault: each clause of an equation is told of, and circles are looked for beside other faults.
  A text that a person sees is looked at though no run has it: an input's own equation, and the one for all other elements where every element has its own.
  What is not told is what only comes of another fault, so a variable that is wrong is no fault of its readers.
- **A finding is whose it is.**
  `Flat::finding` names the variable that a person wrote, in the model they wrote it in, once however many uses that model has.
- **What a person is told does not turn on the last bit of the maths library.**
  A sine, an exponential, a logarithm or a power has another one on another machine.
  Each goes through `arithmetic::from_library`, where the `shaken` feature moves it, for the tests that find out what it decides.
- **Every element is as if it had been written out.**
  An array equation means its elements' equations; `tests/written_out.rs` holds random models to that, a hundred in the suite and 50,000 as a gate.
  `tests/lined_up.rs` holds the functions that give arrays to the same with a variable for each argument, for arrays over every dimension that goes with the equation's.
  When a part of the language that arrays can have is added, add it to the generator there.
  What each is written out to is also worked out by `tests/reader.rs`, which shares no code with the crate: keep it so, and what it knows to what those texts have.
- **What is checked is checked of each.**
  Equations worked out together, the edges of a graph, the elements of a list: a check of the first or of a neighbour does not stand for the rest.
  An order that misses one edge, or one equation too many in a group, gives a wrong number and says nothing.
- **Sharing changes no bit.**
  `emit_alone` makes a program in which no equation shares anything with another, for the tests alone; their rows and every random model run as both.
- **An argument means what a variable that holds it would.**
  An array function's arguments are lowered where the dimensions it goes along are at axes of its own (`array.rs`, `with_own_axis`), so everything in them moves together.
- **All sizes have a limit** (`finding.rs`, `Limits`), counted before the memory is asked for, and each has a sentence.
  A test sets its own limits; no test builds a large model to reach one.
- **Nothing is deeper than the stack of a browser.**
  Every pass follows an expression on the stack, so the parser refuses one that is nested deeper than `DEEPEST`, which says what that rests on; a stack that overflows breaks the whole wasm module.
  A sum has no depth: whoever goes through a tree goes through the terms of a chain one after another (`Ast::terms`), and an expression that gets tall all the same is held in a variable of its own (`Lower::held`).
  `Limits::tallest` says how tall, and tests lower it to take every equation apart.
  `the_deepest_there_can_be` runs each form at the limit on a small stack, here and for units, and `src/engine/tests/deep-equations.test.ts` does it with the module as built.
- **What Vensim, Stella or XMILE does is cited or marked unverified** where the code depends on it.

## Loops

`loops/` works out which feedback loops drive a run, and when ([the method](/docs/reference/ltm--loops-that-matter.md)).
It makes the run again from its `History`, by a program of its own, and gives a host plain data: `Loops` (loops, families, groups) from a `LoopSearch`, and `Links`.
Nothing is asked of a run before it is made, and one that nobody asks for its loops pays nothing.

- `split.rs` gives a variable to each thing that a loop counts as a step (a net flow, a reduction inside an equation, what a `PREVIOUS` takes), and finds the terms of sums; `links.rs` finds every link from what the equations read, and which can be scored together; `score.rs` works each target's own equation out again over the step before with one source moved.
  A part of an equation that has a variable of its own (`Role::Part`: of a tall one, or what each table gives where one is picked as the model runs) is no step: it is worked out with the equation that reads it, so a long equation has the links of a short one.
- `edges.rs` has those links as a search has them, with macros' insides left out; `search.rs` finds every loop whose links act at one time, within a limit of work, and `strong.rs` the strongest at each row where that is too many; `tally.rs` adds up what is seen, and `choose.rs` picks what is worth telling.
  What is told is families, some two hundred at most, with their loops as far as there is room for their scores (`Ask::told`).
- `report.rs` puts names to loops, families and links; `periods.rs` says which of some loops led and when.
- `conveyors.rs` has a conveyor as a step on the way round: a stock that its net flow changes, whose content moves what leaves at its end as if all on it were mixed (the reference, section 7.2).
  The method has no rule for the other ways through one, a leak or what changes how it carries.
  A link by those is `How::Unscored`: it has a sign and no score, and a loop with one is known from the structure, which says what it passes (`Loop::unscored`), and is not among a run's, which says that there are such and in which groups (`Loops::unscored`, `Group::leaves_out`).

A `LoopSearch` is of a run, or of what the equations make (`of_structure`): those have no scores, and `settled.rs` says which links have a sign.
A function there is one link however many it has inside, and of its ways one that does something goes before one that does nothing.
Where nothing moves in a run it is of the structure too.

What holds there:

- **A score of exactly zero is no effect.**
  With nothing moved an equation worked out again gives the run's own value to the last bit, whatever the run's program shares, so what does not act is not taken for something that does.
  A change by some tens of a value's last bits is its rounding, and none (`ROUNDING` in `score.rs`): it is another on another machine, and each such change would be a whole effect of whatever moved.
  Nor does rounding pick which of two ways that are as strong is followed (`STRONGER` in `strong.rs`).
- **A sign is stated without a run only where the equation settles it** (`settled.rs`): the target can only go one way as the source goes up, with a constant for its value and whatever else changes for anything that its own equation can give.
  Never try the equation at a point: that is a sign at the point, and a run can show the other.
  Of a run, what it did not move is settled in the same way by the values that it had.
  The structure's loops can be asked for with the signs that links had in a run (`LoopSearch::of_structure_in_run`), where the equations settle none.
- **Two sources are moved together only where no value reads both,** wanted as links or not (`links.rs`, `apart`).
- **A loop passes a reduction once.**
  A reduction in a person's equation is a node wherever it stands: at the top, in an argument, in what a `PREVIOUS` takes.
  One inside a function is the function's, which is a step on the way and no node (`Flat::is_inside`).
- **A link is all the ways there are** from one variable to another (`links`), as they are read and in each total of the equation, with all the elements of an array together.
  Of the ways through a function the strongest is the function's, in a link as in a loop.
- **A loop is measured against its group:** the places that all feed each other, elements each by themselves.
- **No loop leads where elements of an array meet in a total** (`Ready::meeting`), which is one rule in one place because it may change.
- **A family is known by its `id`,** which is made of what its loops go through, so it is one family in every run of a model and in its structure; a group has one as well.
  The parts of an id are added up around a loop, so each has to be mixed well (`edges.rs`, `mix`): loops through the same variables in another order are another family.
- **A family's share is all that its loops did,** with the sign of the larger part of them, so what an array's elements do is not lost where some of them go the other way.
- **A host can say which loops are always told** (`finish`), by their variables as a set.
- **Work is counted and not timed,** so an answer is the same on every machine; one that was cut short says so.

`tests/loops_written_out.rs` holds the loops of random models to the definition: each score worked out by brute force over the model written out, by `tests/reader.rs`, and each cycle found by trying every path.
  It does so for models with conveyors too (`many_conveyors::Maker`), a hundred in the suite and 20,000 as a gate.

## Generated code

Where the library is WebAssembly, `wasm/` makes WebAssembly of a program's instructions, and the run loop has that work out the values of a step where it would otherwise interpret.
Only the equations are generated: starting, the clock, saving, stopping and going on, giving a run numbers, conveyors and loops are in one place, whatever runs a step.
A native build has the generator and no use for it.

- `mod.rs` is what a host sees: `is_worth_it` says whether code pays for a run (`pays`, a rule that was measured), `Unmade` has the bytes of the modules that the host is to make, and `Generated` is the code of a project, which a `Run` is given (`Run::work_out_by`).
  It has the list of the functions that a module takes from its host, which are what `Lent` does and a few of arithmetic.
- `values.rs` reads a stretch of a phase's instructions as values, each of which knows what it is made of, and what becomes of them: what is stored, and what the interpreter is asked to do in between.
- `write.rs` puts values on the stack of WebAssembly, holding in a local what is wanted again; `asm.rs` is the binary format.
- `tables.rs` is lookup tables as the code reads them, `known.rs` what is known of memory before a run, and which programs are alike enough to have the same code.

What holds there:

- **It gives the interpreter's numbers to the last bit.**
  An operation is an instruction of WebAssembly that is defined to give the same, or a call of the function that the interpreter calls (`arithmetic.rs`, `table::between`).
  When an operation or an instruction is added, add it to `everyOperation` or the random models in `src/engine/tests/random-models.ts`.
- **What is not known goes to the interpreter,** a stretch of instructions at a time: what is rare, and what works on more than 64 elements, which its loops do as fast.
  Before one all that is known is in memory and after it nothing is, so a new instruction needs only a line in `values::elements`.
- **An equation does not read what it writes, and temporaries end with it** (`Program::starts`).
  A value that is in memory is read when it is wanted, which is right for that reason alone; the reader asserts it in tests (`Reader::write`), over random models of every kind, so an instruction that is added has to be in one.
- **A module depends on its own equations and where their variables are, and on nothing else.**
  So an edit makes a few modules anew, and what the host's engine compiled the others to stays as fast as it was.
  That is why what is kept comes before the constants in memory, why an instruction is counted from its module's first, and why the place of a variable says where a module can end.
- **A number of the model is read from memory,** so that a run can be given another.
  The one that is not is a selection's action: a run that has another than the code was made for is interpreted (`Known::assumed`).

Nothing in this crate can run a module.
`src/engine/tests/generated.test.ts` does, and holds it to the interpreter over random models, and as a gate over every model under `test/` and the random models of this crate, which `tests/json.rs` writes for it.

## The words

Each has one meaning in the code and its comments.

- A **place** is an address in the machine's memory.
  (A finding's `Place` is where in a text it is.)
- A **position** is where something is along one dimension or one axis: from 0 on in the code, from 1 on in an equation.
- A **link** is from a place to a place whose equation reads it, and a **way** is one or more of them between variables that a person wrote.
  A **family** is the loops through the same variables by the same ways, whatever the elements.
- An **element** is its number in the whole array, the last dimension going fastest.
- A **phase** is one of a program's lists of instructions, and a **part** a stretch of one that is a module by itself.
- A **row** is what a run saves at one step.
  A **line** is what a sort, a rank or an allocation works on, along the last dimension of its argument.
  `RANK` is Vensim's `VECTOR RANK`, which gives every element's place in its line, and not XMILE's function of that name (1.0 section 3.7.1.3), which gives the index of one element.
  So an equation for one value that calls XMILE's is refused, as one that has an array where a value belongs.
- An **axis** is one of an equation's own numbering, and a dimension is one of the model's: an equation can have two axes over one dimension.
  A reduction **goes through** its axes.

Rows of small models in a few lines of text (`tests/text.rs`) are how most of it is tested: `tests/` has a file for each subject.
`tests/met.rs` and `tests/issues.rs` have the faults that people met in models, each by its issue: a new one gets its row there.
