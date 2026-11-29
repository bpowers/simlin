# layout_eval_baseline.json

The committed baseline `CorpusReport` that `examples/layout_eval/` diffs every normal run against (per-model Mann-Whitney verdicts plus a paired signed-rank aggregate).
A baseline's costs are comparable only with a run priced by the same cost.

## How this snapshot was seeded

The whole corpus at a reduced seed count, so any model's regression trips the diff:

```
LAYOUT_EVAL_SEEDS=8 LAYOUT_EVAL_WRITE_BASELINE=1 \
  cargo run --release -p simlin-tests --features instruments --example layout_eval
```

The sweep takes a few minutes (WRLD3 and covid19 dominate).

## When to regenerate

- **When the cost changes** (`src/simlin-layout/src/cost.rs`: a term, a weight, or what a term measures): the stored costs no longer mean what the current cost says.
- **When the corpus changes**: models missing from either side are skipped by the comparison, so a renamed or replaced model silently drops out.
- **After landing an intentional layout improvement**, so the next change is measured against it.
