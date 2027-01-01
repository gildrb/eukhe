---
name: autoresearch
description: "Use /autoresearch or benchmark iterative gains in speed, size, memory or score."
---

# Autoresearch

Use the Python REPL. For full signatures and storage see the [API reference](./references/api.md).

**Simplifying code?** Use the erasure skill and a protected `autoresearch/erasure-…` branch or a branch the operator registered with `erasure.protectBranch`. Require enforcement and a clean, committed harness before init. Never switch branches, edit the referee or change the metric to get a keep.

1. Read the target; choose metric and workload. Use root `autoresearch.sh`: identical workload, fixed seeds, no network or clock, exit 0 on success and non-zero otherwise. Print `METRIC <name>=<value>`; extra lines for secondary metrics.
2. Run `bash autoresearch.sh` until it exits 0 and prints the metric.
3. `await autoresearch.init(name, metric, goal=..., direction="lower", scope=[...])`. Off an `autoresearch/*` branch the tree must be clean.

## Loop

1. Baseline: `await autoresearch.run()`, then `await autoresearch.log("keep", "baseline")`.
2. Make one coherent change, `await autoresearch.run()`, log before the next run. Confidence below 2x noise floor: repeat before keeping.
3. `keep` requires improvement. Otherwise use `discard` (flat/worse), `crash` (run failed), or `checks_failed` (checks failed). Normally those reset the tree. On protected branches the baseline commits nothing, later keeps require independent approval of the measured trees, and non-keeps preserve the worktree. Isolate each cut.
4. `await autoresearch.notes(idea="...")` records lessons and next ideas. After reset, `await autoresearch.state()` gives the goal, runs, best, pending run and notes.

Challenge guards before competing edits. Freeze `f = await autoresearch.trials(spec)`, then `await autoresearch.trials(spec, proposals, baseline=f["baseline"])`. A winner suggests an index, not a keep.

## Rules

- NEVER game the benchmark or overfit to its workload. Preserve correctness.
- NEVER edit `autoresearch.sh` mid-segment. To change it, the metric or the direction: `init(..., new_segment=True)`, then a new baseline.
- Stay in scope. A keep that changes paths outside `scope` needs `justification=`.
- A run that looks wrong (reward-hacked, broken workload): `flag_runs=[{"run": n, "reason": "..."}]` on the next log.
- If no admissible cut remains in a protected loop, log any finished pending run (`checks_failed` for refused evidence), call `await autoresearch.stop()` and report why. Otherwise iterate until `state()["mode"]` is `off`. Report the best admitted result, not the best observed score.
