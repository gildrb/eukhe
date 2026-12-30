---
name: eukhe-verify-nextest-and-headless-snapshots
description: "Run Eukhe nextest, diagnose headless frames or recover edits after reset."
---

# Eukhe focused verification

Run from the assigned checkout’s root, not a fixed worktree. Use the clean environment in `skill://eukhe-maintenance/gates.md` for every nextest command; inherited `EUKHE_*` may point at live sessions.

## Nextest filters and counts

- Filters apply across selected packages. Check the summary actually ran the suites you meant. A lone `1 test run` is a warning sign.
- Run each package or integration suite separately when filters differ:
  - `cargo nextest run -p eukhe-tui --lib --no-fail-fast`
  - `cargo nextest run -p eukhe-tui --test model_hub_headless --test settings_menu_headless --no-fail-fast`
  - `cargo nextest run -p eukhe-ai utils::transcript openai_completions --no-fail-fast`
  - `cargo nextest run -p eukhe-core stream_rules rules_live --no-fail-fast`
  - `cargo nextest run -p eukhe-types slash --no-fail-fast`
- `--test NAME` selects integration binaries (`src/apps/tui/tests/` for the TUI examples); `--lib` selects library tests. Check `Starting N tests across M binaries`, final counts and flaky retries. The `pre-push` profile excludes `*_e2e` binaries, not `*_headless`.
- Background/cargo jobs can hold the build lock; wait on their settled result rather than starting another compile loop.
- Compile errors in unrelated concurrently edited files (for example `src/integrations/ai/src/api/anthropic_messages/sse.rs`) do not mean the touched crate is broken; recheck once the tree settles.

## Shared-worktree reset risk

- Suspect a reset or workspace switch? Check the assigned checkout and its changes (`jj st` and `jj diff` in jj, `git status` and `git diff` in Git) rather than relying on a branch name.
- Recover missing edits from the prior diff only after reconciling concurrent work. Do not overwrite another session's files or commit while others hold claims.
- After changing a feature's behavior, re-check the affected tests too; resets can revert tests even when source survives.

## Frame-driven headless snapshots

- Headless tests assert on captured frames. `first_frame_with(needle)` finds only the first matching frame; a later frame may show a different step or cleared state. Choose the frame by the exact state you assert and verify wait steps match the same state.
- Terminal height/width truncates visible rows. Offscreen rows appear absent, so assertions must cover only rows in the captured frame or raise the test height.
- Modal flows change selection order. With picker-first `/model` and `/models` opening the roles hub, do not assume the old role order or key counts; assert the selected row and key sequence against current behavior.
- Frames render trailing values only for rendered rows; parse labels against a single known frame rather than combining frames.

## Focused loop

1. `cargo check --locked -p <crate> --all-targets` for each touched package.
2. Run each relevant nextest suite separately; read failure assertions and actual vs expected output.
3. Update tests for intentional UI/text/role changes, rerun the exact suite, then rerun the broader lib suite.
4. Report exact passing counts and any remaining failure with file/line.
