---
name: eukhe-verify-nextest-and-headless-snapshots
description: Focused verification for the eukhe workspace; run nextest accurately, protect edits in a shared worktree, and diagnose frame-driven headless snapshots. Use when testing eukhe crates, verifying UI flows in eukhe-tui headless tests, or checking whether edits survived a concurrent reset.
---

# Eukhe focused verification

Workspace: `/home/gilrodrigues/repos/eukhe`.

## Nextest filters and counts

- Multiple `-p`/filter arguments can combine into one workspace filter; verify the summary actually ran the suites you meant. A lone `1 test run` is a warning sign.
- Run each package or integration suite separately when filters differ:
  - `cargo nextest run -p eukhe-tui --lib --no-fail-fast`
  - `cargo nextest run -p eukhe-tui --test model_hub_headless --test settings_menu_headless --no-fail-fast`
  - `cargo nextest run -p eukhe-ai utils::transcript openai_completions --no-fail-fast`
  - `cargo nextest run -p eukhe-core stream_rules rules_live --no-fail-fast`
  - `cargo nextest run -p eukhe-types slash --no-fail-fast`
- `--test NAME` selects integration binaries; without it lib tests run too. Check `Starting N tests across M binaries` and final summary.
- Background/cargo jobs can hold the build lock; wait on their settled result rather than starting another compile loop.
- Compile errors in unrelated concurrently edited files (for example `eukhe-ai/src/api/anthropic_messages/sse.rs`) do not mean the touched crate is broken; recheck once the tree settles.

## Shared-worktree reset risk

- Other sessions can reset or switch this worktree while you work. Before trusting an edit, re-check the actual files (`grep` for a marker) and `git rev-parse --abbrev-ref HEAD`.
- If edits vanish, reapply them; do not overwrite other sessions' active files. Avoid commits while other sessions hold claims.
- After changing a feature's behavior, re-check the affected tests too; resets can revert tests even when source survives.

## Frame-driven headless snapshots

- Headless tests assert on captured frames. `first_frame_with(needle)` finds only the first matching frame; a later frame may show a different step or cleared state. Choose the frame by the exact state you assert and verify wait steps match the same state.
- Terminal height/width truncates visible rows. Offscreen rows appear absent, so assertions must cover only rows in the captured frame or raise the test height.
- Modal flows change selection order. With picker-first `/model` and `/models` opening the roles hub, do not assume the old role order or key counts; assert the selected row and key sequence against current behavior.
- Frames render trailing values only for rendered rows; parse labels against a single known frame rather than combining frames.

## Focused loop

1. `cargo check -p <touched crates> --all-targets`.
2. Run each relevant nextest suite separately; read failure assertions and actual vs expected output.
3. Update tests for intentional UI/text/role changes, rerun the exact suite, then rerun the broader lib suite.
4. Report exact passing counts and any remaining failure with file/line.
