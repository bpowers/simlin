# Vensim Equation Syntax

Simlin's equations are in XMILE's syntax.
When it opens a Vensim `.mdl` file, it turns each equation into that, and turns it back when it writes the file.
These tables say what becomes of Vensim's functions, for reading a model that came from Vensim and for writing what a Vensim equation says.

## Functions

### Core

| Vensim | XMILE (Simlin) | Notes |
|--------|----------------|-------|
| `IF THEN ELSE(cond > 0, a, b)` | `IF cond > 0 THEN a ELSE b` | |
| `ZIDZ(a, b)` | `SAFEDIV(a, b)` | 0 when `b` is 0 |
| `XIDZ(a, b, x)` | `SAFEDIV(a, b, x)` | `x` when `b` is 0 |
| `INITIAL(a)` | `INIT(a)` | The value at the start of the run |
| `SAMPLE IF TRUE(cond > 0, a, init)` | `IF cond > 0 THEN a ELSE PREVIOUS(SELF, init)` | |

`INTEG` makes a stock (see below).
`ACTIVE INITIAL(active, init)` makes a variable with the equation `active`, and `init` is kept apart from it for the start of the run.

### Delays and smooths

| Vensim | XMILE (Simlin) | Notes |
|--------|----------------|-------|
| `SMOOTH(input, delay)` | `SMTH1(input, delay)` | First-order exponential smooth |
| `SMOOTHI(input, delay, init)` | `SMTH1(input, delay, init)` | |
| `SMOOTH3(input, delay)` | `SMTH3(input, delay)` | Third-order |
| `SMOOTH3I(input, delay, init)` | `SMTH3(input, delay, init)` | |
| `SMOOTH N(input, delay, init, 3)` | `SMTHN(input, delay, 3, init)` | The order comes before the initial value |
| `DELAY1(input, delay)` | `DELAY1(input, delay)` | First-order material delay |
| `DELAY1I(input, delay, init)` | `DELAY1(input, delay, init)` | |
| `DELAY3(input, delay)` | `DELAY3(input, delay)` | Third-order |
| `DELAY3I(input, delay, init)` | `DELAY3(input, delay, init)` | |
| `DELAY N(input, delay, init, 3)` | `DELAYN(input, delay, 3, init)` | The order comes before the initial value |
| `DELAY FIXED(input, delay, init)` | `DELAY(input, delay, init)` | The input exactly `delay` earlier, which `DELAY1` and `DELAY3` are not |
| `FORECAST(input, average, horizon)` | `FORCST(input, average, horizon)` | |

### Numbers

| Vensim | XMILE (Simlin) | Notes |
|--------|----------------|-------|
| `LOG(a)` | `LOG10(a)` | Vensim's `LOG` of one argument is base 10 |
| `LOG(a, b)` | `LN(a) / LN(b)` | |
| `INTEGER(a)` | `TRUNC(a)` | Toward zero; `INT` rounds down |
| `MODULO(a, b)` | `REM(a, b)` | The sign of `a`; `a MOD b` has the sign of `b` |
| `QUANTUM(a, b)` | `QUANTUM(a, b)` | |
| `SSHAPE(a, bottom, top)` | `SSHAPE(a, bottom, top)` | |
| `NPV(input, rate, init, factor)` | `NPV(input, rate, init, factor)` | |

`:AND:`, `:OR:` and `:NOT:` are `AND`, `OR` and `NOT`.
`ABS`, `EXP`, `LN`, `SQRT`, `SIN`, `COS`, `TAN`, `ARCSIN`, `ARCCOS`, `ARCTAN`, `MIN`, `MAX`, `STEP` and `RAMP` are written as in Vensim.

`PULSE` is not: Vensim's `PULSE(start, width)` is 1 for `width` from `start`, and XMILE's `PULSE(volume, first, interval)` is a train of impulses.
A Vensim `PULSE` becomes the comparison it makes, `IF TIME + DT / 2 > start AND TIME + DT / 2 < start + width THEN 1 ELSE 0`, and `PULSE TRAIN` a longer one.

### Lookups

| Vensim | XMILE (Simlin) | Notes |
|--------|----------------|-------|
| `table(a)` | `LOOKUP(table, a)` | Constant beyond the ends of the table |
| `LOOKUP FORWARD(table, a)` | `LOOKUP_FORWARD(table, a)` | The next point's value |
| `LOOKUP BACKWARD(table, a)` | `LOOKUP_BACKWARD(table, a)` | The last point's value |
| `LOOKUP EXTRAPOLATE(table, a)` | `LOOKUP_EXTRAPOLATE(table, a)` | Goes on beyond the ends as it was |

### Arrays

| Vensim | XMILE (Simlin) | Notes |
|--------|----------------|-------|
| `SUM(arr[Dim!])` | `SUM(arr[*])` | |
| `VMAX(arr[Dim!])` | `MAX(arr[*])` | |
| `VMIN(arr[Dim!])` | `MIN(arr[*])` | |
| `ELMCOUNT(Dim)` | `SIZE(Dim)` | |
| `VECTOR RANK(arr[Dim], 1)` | `RANK(arr[Dim], 1)` | |
| `VECTOR SORT ORDER(arr[Dim], 1)` | `VECTOR SORT ORDER(arr[Dim], 1)` | |
| `VECTOR ELM MAP(arr[one], 1)` | `VECTOR ELM MAP(arr[one], 1)` | |
| `VECTOR SELECT(arr[Dim!], arr[Dim!], 0, 0, 0)` | `VECTOR SELECT(arr[*], arr[*], 0, 0, 0)` | |

### What Simlin does not have

A variable that uses one of these has an error, and the model does not simulate:

| Vensim |
|--------|
| `RANDOM UNIFORM(0, 1, 5)` |
| `RANDOM NORMAL(0, 1, 0.5, 0.1, 5)` |
| `RANDOM PINK NOISE(0, 1, 2, 5)` |
| `LOOKUP INVERT(table, a)` |

## Naming Conventions

- **Vensim** uses spaces in variable names: `Birth Rate`
- **XMILE / Simlin** uses underscores: `birth_rate`
- Names are case-insensitive in equations
- The engine canonicalizes all names to lowercase with underscores

## Equation Format Differences

Vensim equations use a block format with units and comments:

```
Birth Rate = Birth Fraction * Population
  ~ people/year
  ~ The annual number of births.
  |
```

In XMILE / Simlin, units and documentation are separate XML attributes or JSON fields, not embedded in the equation string. Equations contain only the mathematical expression:

```
birth_fraction * population
```

## Subscript (Array) Syntax

Vensim subscript bang syntax sums over a dimension:

```
Total Sales = SUM(Sales[Region!])
```

This becomes a wildcard sum in XMILE:

```
SUM(sales[*])
```

For named subdimensions, the bang resolves to a subrange wildcard:

```
SUM(sales[Region.*])
```

## Stocks

A Vensim stock is an `INTEG` equation:

```
Population = INTEG(births - deaths, initial population)
```

In Simlin a stock has an initial value, `initial_population`, and lists of the flows that fill it (`births`) and drain it (`deaths`).
There is no `INTEG` function.
Where the first argument is not a sum of flows, the stock gets one flow with that equation, named after the stock: `population_net_flow`.
