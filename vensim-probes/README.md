# External-tool probe models

Questions about Vensim and Stella that neither their documentation nor the runs checked in under `test/` settle.
Each model is small, self-contained, and uses values chosen so that every candidate rule gives a different output.
Someone with the tool opens the model, runs it, and reports what it prints.

Each `.mdl` carries a generated sketch, so it opens with a visible diagram: `cargo run -p simlin-tests --features instruments --example layout_probe_models` replaces the sketch block and leaves the equation text byte-identical.
The Simlin columns are what `simlin simulate vensim-probes/<model>` prints, with its `NaN` written as Vensim's `:NA:`.

| model | tool | status |
|---|---|---|
| `elm_map_computed_source.mdl` | Vensim DSS | answered 2026-08-04 |
| `repeated_dimension.mdl` | Vensim DSS | answered 2026-08-04 |
| `elm_map_variable_sources.mdl` | Vensim DSS | awaiting a run |
| `stella_repeated_dimension.stmx` | Stella | awaiting a run |

## 1. `elm_map_computed_source.mdl`: answered

**Question:** may argument 1 of `VECTOR ELM MAP` be an expression, and if so what does the mapping range over?

**Answer:** it may not.
Vensim refuses to simulate the model: `Argument 1 to function VECTOR ELM MAP must be a normal variable` (raised for `probe elem expr`).
It stopped before giving values, so the `probe helper *` rows went unanswered, and model 3 asks them again.

Simlin refuses it too, and says to give the expression a variable of its own.

## 2. `repeated_dimension.mdl`: answered

**Question:** does Vensim accept a variable declared over the same subscript range twice (`sq[DimA,DimA]`), and if so what does reading it mean?

**Answer:** it does not.
Vensim refuses to simulate the model: `DimA appears more than once on LHS` (raised for `probe copy`).
So no model from Vensim has the shape.

XMILE does have it: `docs/reference/xmile-v1.0.html` shows "A 2D non-apply-to-all array with dimensions X by X, where X is size 2", with `<dim name="X"/><dim name="X"/>`.
The specification shows the declaration alone, with an equation for each element, and does not say what a reference such as `sq[X,X]` means.
Simlin reads it as the two-dimensional array that it is (`each_occurrence_of_a_repeated_active_dimension_reads_its_own_axis` in `src/simlin-tests/tests/integration/simulate.rs`), and model 4 asks Stella.

## 3. `elm_map_variable_sources.mdl`: awaiting a Vensim run

What model 1 could not answer, with a variable as every argument, so that it simulates.

**Question:** where does `VECTOR ELM MAP(helper[DimA], off[DimA])` count from?
Simlin counts from the element that the reference names, which is what Vensim's page on the function says and what the run in `test/sdeverywhere/models/vector/vector.dat` shows for a slice, `d[DimA,B1]`.
No run checked in has a whole variable there.

The values: `d` is stored as `[1,4,2,5,3,6]`; `off = [0,1,1]`; `off2 = [0,1,2]`; `helper[DimA] = d[DimA,B1]` = `[1,2,3]`; `x = [1,2,3,4,5]`, and `three` is its third element.

| variable | equation | Simlin | if it counted from the first element |
|---|---|---|---|
| `ctl slice` | `VECTOR ELM MAP(d[DimA,B1], off[DimA])` | `1,1,5,5,6,6`, as `vector.dat` has it | |
| `ctl elem` | `VECTOR ELM MAP(x[three], (DimA - 1))` | `3,4,5` | |
| `ctl elem off` | `VECTOR ELM MAP(x[three], off2[DimA])` | `3,4,5` | |
| `probe helper elem` | `VECTOR ELM MAP(helper[A1], off[DimA])` | `1,1,2,2,2,2` | `1,1,2,2,2,2` |
| `probe helper slice` | `VECTOR ELM MAP(helper[DimA], off[DimA])` | `1,1,3,3,:NA:,:NA:` | `1,1,2,2,2,2` |

How to read the last row:

- `1,1,3,3,:NA:,:NA:`: Simlin agrees.
- `1,1,2,2,2,2`: Simlin counts from the wrong element for a whole variable.
- An error about `helper[DimA]`: Vensim takes only a single element there, and Simlin allows more than Vensim does.

## 4. `stella_repeated_dimension.stmx`: awaiting a Stella run

**Question:** does Stella read a variable declared over the same dimension twice, and how?
XMILE shows the declaration and Vensim refuses it, so Stella says whether any tool that people use has the shape.

`sq[i,j] = 10*i + j`, so every element is distinct.

| variable | equation | Simlin | if it read the diagonal |
|---|---|---|---|
| `probe_copy` | `sq[X, X]` | `11,12,13, 21,22,23, 31,32,33` | `11,11,11, 22,22,22, 33,33,33` |
| `probe_row` | `SUM(sq[X, *])` | `36, 66, 96` | `11, 22, 33` |
| `probe_sum` | `SUM(sq[*, *])` | `198` | `66` |
