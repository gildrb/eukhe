---
name: autoresearch
description: "Use /autoresearch or benchmark iterative gains in speed, size, memory or score."
---

# Autoresearch

Use the Python REPL. For full signatures and storage see the [API reference](./references/api.md).

1. Read the target; choose metric and workload. Write root `autoresearch.sh`: identical workload, fixed seeds, no network or clock, exit 0 on success and non-zero otherwise. Print `METRIC <name>=<value>`; extra lines for secondary metrics.
2. Run `bash autoresearch.sh` until it exits 0 and prints the metric.
3. `await autoresearch.init(name, metric, goal=..., direction="lower", scope=[...])`. Off an `autoresearch/*` branch the tree must be clean.

## Loop

1. Baseline: `await autoresearch.run()`, then `await autoresearch.log("keep", "baseline")`.
2. Make one coherent change, `await autoresearch.run()`, log before the next run. Confidence below 2x noise floor: repeat before keeping.
3. `keep` commits only improvements (host refuses others with a reason). All other statuses reset the tree: `discard` flat/worse, `crash` run failed, `checks_failed` run passed but checks failed.
4. `await autoresearch.notes(idea="...")` records lessons and next ideas. After reset, `await autoresearch.state()` gives the goal, runs, best, pending run and notes.

## Rules

- NEVER game the benchmark or overfit to its workload. Preserve correctness.
- NEVER edit `autoresearch.sh` mid-segment. To change it, the metric or the direction: `init(..., new_segment=True)`, then a new baseline.
- Stay in scope. A keep that changes paths outside `scope` needs `justification=`.
- A run that looks wrong (reward-hacked, broken workload): `flag_runs=[{"run": n, "reason": "..."}]` on the next log.
- A logged run is no stopping point: go on to the next experiment. Stop only when `state()["mode"]` is `off` (the iteration cap, `/autoresearch off`, or a branch change), then report the best result.
