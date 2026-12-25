# AGENTS.md

Rules for work on eukhe (gildrb/eukhe, branch `main`). A fork of the
first project in README.md's Credits (remote `upstream`).

## Attention

The user's attention is eukhe's one scarce input: a question per action caps the work at the rate they answer, and stops it while they are away (`spec/README.md` pillar `attention`).

- Decide, act, report. Never stop to ask for permission or confirmation; end with what was done, assumed and left.
- Ask only when the goal is ambiguous in a way no evidence (code, spec, history, a check run) can settle.
- A change never adds a question, approval, confirmation or wait on the user to a run, on any surface, tool, prompt or skill. Trust comes from checks that bite, limits, crash recovery, snapshots and the end-of-run report.

## Repository

- Never set git identity (`user.name`/`user.email`, `-c`, `GIT_AUTHOR_*`/`GIT_COMMITTER_*`). Commits use the ambient git config. Missing identity: report it. Allowed: `*_DATE` variables (the golden corpus pins them), throwaway repos made by tests.
- No `Co-authored-by` trailers.
- CI runs only on this machine; GitHub runs no gate; no pull requests.
  - `make hooks` installs the prek hooks (`.pre-commit-config.yaml`). pre-commit (< 1 min): `make ci-fast`. pre-push (< 5 min): fmt, secrets, clippy and unit tests (nextest profile `pre-push`: no `*_e2e` suite) on the touched crates, the proofs the Bend change reaches (`.github/scripts/bend_proofs.py`), `make dashboard-ui` when `crates/eukhe-dashboard/ui/` changed, `make nix-vendor` (the source build's vendored dependencies, `nix build .#eukhe-from-source.cargoDeps`: a Cargo.lock change without its hash in `nix/source.nix` fails) when `Cargo.lock`, `flake.nix`, `flake.lock` or `nix/` changed, `gate.py --lock-only`; on the pushed commits in the pushing worktree; no lock. Docs (`spec/`, root Markdown other than `README.md`) build no crate: no clippy or tests for them.
  - Tools and build env: `mise.toml` (cargo-nextest; sccache for every worktree, `RUSTUP_TOOLCHAIN` unset so `rust-toolchain.toml` rules); the gate scripts load it.
  - A stale `sccache` server (its client and server versions differ after a tool move) serves objects another rustc built: the build fails with `E0514`/`E0786` "incompatible version of rustc" or "invalid metadata files" on registry crates, and `cargo clean` does not clear it because the objects come back from the cache. Fix: `pkill -x sccache`, `rm -rf ~/.cache/sccache`, then rebuild.
  - The durable cause is a mixed-toolchain build: when `rustup`'s default differs from `rust-toolchain.toml` and `mise.toml` unsets `RUSTUP_TOOLCHAIN`, part of a build writes objects from the default's rustc that the pinned build then refuses. Keep one toolchain: `rustup default` must name the pinned one. Until it does, pin per invocation: `env -u RUSTUP_TOOLCHAIN RUSTC=$HOME/.rustup/toolchains/<pinned>/bin/rustc RUSTC_WRAPPER= cargo …`. The runner is not the problem: `cargo test --no-run` fails identically to `cargo nextest run`, so no alternative to nextest fixes it.
  - A second, independent cause of the same errors is the sandbox's overlay base (`~/.local/state/ovnfs/uppers/<base>/target/`), which holds a whole cargo target dir another rustc built. Artifact paths are keyed by a metadata hash, so a crate whose hash matches one of those objects resolves to the foreign rlib and `cargo test --no-run` dies on it while `cargo build` and `cargo clippy` pass. `cargo clean` cannot remove it and a fresh `CARGO_TARGET_DIR` does not dodge it. Shifting the profile moves the hashes out of collision for some crates (`CARGO_PROFILE_DEV_DEBUG=0`), which is why the same command can pass once and fail the next; there is no durable fix from inside the workspace.
  - Cargo profiles (root `Cargo.toml`): `dev`/`test` and `release` are tuned for build time (local loops); `dist` is the shipped build (`eukhe-release.yml`, `nix/source.nix`, `make release-dry-run`/`package`), tuned for size. Size work goes in `dist`; a slower everyday profile needs measured numbers that justify it.
  - Never skip hooks (`--no-verify`).
  - `.github/scripts/toolchain.env` pins the Bend and Lean releases.
  - Nightly, a systemd user timer runs `.github/scripts/ci_nightly.py run`: full gate (`make ci-local`, < 30 min: every test, nextest profile `nightly`, and the doctests; `bend PROOF.bend --verdict`; `make sdk-ts`) on origin/main, without publishing. A test failing once then passing is flaky: named in the summary, not red; failing twice is red. `make nightly-status` shows the result. Releases are manual: `make release` runs the full gate, builds Linux x64, and dispatches `eukhe-release.yml` for that commit, which releases `eukhe-v<X.Y.P>` (title `Eukhe v<X.Y.P>`, next patch of the `Cargo.toml` series `X.Y.0`) and writes `nix/release.json`.
  - Between releases `eukhe-check.timer` runs the full gate on the latest `origin/main` without publishing. `make check-status` shows the result. Both gates share a locked build directory. Retry a transient packaging failure with `gh run rerun RUN_ID --failed -R gildrb/eukhe` on the original release, not another release dispatch.
  - `prepare` saves the exact publication as `release-publication`. For a denied `Publish release` step, `python3 .github/scripts/release/recover.py RUN_ID` compares the files against GitHub's attestation records for that run. Add `--publish` with maintainer access to publish and resume pinning. Never move a release tag.
  - `make models-dev-pin` moves the models.dev snapshot (`crates/eukhe-models/catalog`) to models.dev's newest commit and regenerates the catalog fixture. Review the diff, commit it.
  - Linux x64 packaging runs alongside the local gate in rootless Docker (cgroup v2). No host mounts or shared build cache. GitHub imports the checksummed draft only after both pass, builds ARM Linux and macOS, and removes the draft after publishing. For a non-publishing build: `python3 .github/scripts/release/local_linux.py --sha (git rev-parse HEAD) --output /tmp/linux-x64.tar`.
  - The latest green Linux release candidate is `~/.eukhe/ci/linux-x64.tar` (release-sha.txt, checksums, manifest, executable archive and separate decoder). It is available before the ARM jobs finish. It does not update the installed CLI.
  - The release's Linux builds run in `ghcr.io/gildrb/eukhe-build:jammy-<date>` (`.github/scripts/release/Dockerfile`), pinned by digest in `eukhe-release.yml`; to move the toolchain, edit the Dockerfile, `gh workflow run build-image.yml -f tag=jammy-<YYYYMMDD>`, and pin the digest its merge job prints.
- `crates/` holds the Rust crates only (and `crates/eukhe-sdk/ts`, the SDK's npm package). The Python kernel runtime (`rlm/`) and the bundled skills (`skills/`) sit at the root; the release tarball and both Nix packages ship them beside the binary.
- The website (eukhe.com) is gildrb/eukhe-site, with the installer it serves at eukhe.com/install. Its build fetches this repository's `main` (`README.md`, the files it links, `.github/media/`, the Bend pin in `.github/scripts/`), so a README change reaches eukhe.com at the site's next deploy, by hand from eukhe-site.
- `crates/eukhe-sdk/` is the embedding surface: the Rust crate, the TypeScript SDK in `ts/` (npm package `eukhe`: a typed client of `eukhe acp`; Node >= 22), the protocol reference (`README.md`, ACP), the schema (`acp.schema.json`) and the embed agent skill (`SKILL.md`, which `npm pack` copies into the package).
  - `make sdk-ts`: `npm ci`, `npm run check` (build, types, oxlint), `npm test` with the e2e against this checkout's debug eukhe on the faux provider. The full gate runs it after the Rust tests.
  - By hand in `crates/eukhe-sdk/ts`: `npm ci && npm run check && npm test`. The e2e (`test/e2e.test.ts`) runs only when `EUKHE_E2E_BIN` names a built eukhe; `EUKHE_KERNEL_PYTHON` names a kernel interpreter so its sessions skip the kernel download.
  - A change to the `_eukhe/` extensions or `crates/eukhe-sdk/acp.schema.json` updates the SDK's types (`ts/src/`), `README.md` and `ts/README.md` in the same change.
  - Not on npm: publishing is the owner's step, by hand; the release workflow does not publish it.
- Every product name is eukhe.
- Product text never names another agent harness (omp, oh-my-pi, pi, Codex, Claude Code, …) and never compares eukhe with one. Those names belong only in README.md's Credits and in THIRD-PARTY-NOTICES. The rule covers `spec/`, laws and their comments, code comments, docs, help text and commit messages. Say what eukhe does. Wrong: "exactly-once effects, an intent journal per effect (omp has none: its --restore re-runs an interrupted batch)". Right: "exactly-once effects: an intent journal per effect".

## Style and structure

- Crates are prefixed `eukhe-`; one owned area per crate. `eukhe-types` is the only shared vocabulary crate. Dependency direction: Crates table. Minimal public APIs; no god-modules.
- Private modules, explicit public crate API; internals `pub(crate)`.
- Rust and TypeScript files under 2,000 lines, tests included. Split by responsibility; move related tests with extracted code. Bend files: a file past 1,000 lines of laws, proofs or code becomes a folder (the layout above); `LAWS.bend` and `PROOF.bend` hold only imports, at any length.
- No hand-written JavaScript. The scripts eukhe embeds (`include_str!`, the dashboard's `public/` scripts) are TypeScript sources with the generated JavaScript committed beside them, never hand-edited: `make embedded-js` regenerates it, `make embedded-js-check` fails on a type error, a stale file or an output `.gitattributes` does not mark `linguist-generated` (the list: `crates/eukhe-dashboard/ui/scripts/embedded-js.ts`). Vendored third-party scripts stay as shipped, marked `linguist-vendored`.
- Name modules for what they own, never `utils`/`common`. Follow existing structure: `crates/eukhe-core/src/kernel/manager/` (`mod.rs` connects `execution.rs`, `requests.rs`, `teardown.rs`); `crates/eukhe-core/src/cron/store/` (`heartbeat.rs`, `jobs.rs`, `session_artifacts.rs`).
- Inline format args: `format!("{x}")`.
- Collapse `if` statements (clippy::collapsible_if).
- Method references over closures (clippy::redundant_closure_for_method_calls).
- Exhaustive `match`; no wildcard arms.
- No `unsafe` in eukhe code, tests included; every crate inherits `unsafe_code = "forbid"` (`[lints] workspace = true`). Two exceptions, both with crate lints = workspace's with `unsafe_code = "deny"`: `crates/eukhe-bend/src/ffi.rs`, the C boundary to the compiled Bend core (`ffi.rs` carries the one `allow` with its reason); and the per-OS `ffi` modules of `crates/eukhe-desktop` (`macos`, `linux`), the platform APIs: each carries its `allow` with its reason, a `// SAFETY:` invariant on every `unsafe` block, and only safe wrappers, no raw pointers, leave it.
- A core call on input eukhe encoded itself goes through `eukhe_bend::expect_core`, the one place eukhe panics on a compiled-core failure (only an inconsistent build); a caller already returning `Result` propagates `eukhe_bend::Error`.
- New traits: the trait and method signatures state the role and expected implementation behavior; no doc comments unless the user asks.
- No opaque positional `bool`/`Option` parameters: use enums, named methods or newtypes; if unavoidable, an exact `/*param_name*/` comment.
- Native RPITIT trait methods with explicit `Send` bounds (`fn foo(&self) -> impl Future<Output = T> + Send;`), not `#[async_trait]`.
- No single-use helpers that only wrap a call; a named transformation step is its own function (Style).
- Instrument async work at the definition (`#[tracing::instrument(...)]`), not `.instrument(...)` at call sites.

## Style

Functional: data types first, then small pure passes from data to new data. The Bend core already works this way; the Rust around it follows.

- States: enum variants with only their own fields; no boolean, string or int states.
- Code comments: none unless the user asks. One line only for a non-obvious reason the code cannot carry (workaround, ticket, empty catch). No docstrings, top-file/section comments or code narration. Never delete or shorten an existing comment you were not asked to change.
- State machines: one enum with mutually exclusive variants, each carrying only its own fields. A transition consumes the old state and returns the next state (or an error), so no caller can construct or observe a combination the lifecycle forbids. Bool flags, `Option` fields or a status plus side fields whose combinations runtime checks only exclude are the bug.
- Matches on own types list every variant; no `_`.
- Short functions named for what they compute; only a central dispatch match runs long.
- Return new values; mutate only locals; no `&mut` context, RefCell, global or mutable field shared across calls; IO, time, randomness only at the edges.
- Errors: enums in Result; no unwrap/expect/panic on input.
- Speed through data layout and fewer allocations, measured before and after.

## Writing

Dense, telegraphic; only what the reader needs to act on. Cut flattery, history, restated rules. One fact once; lists over prose; example over explanation. README: every line answers "does the reader need this?"; order definition, Install (one command first), Use (first commands, then --help), one section per differentiator (≤3 bullets), Components (one line each), Limitations, Credits, License; cut settings, flags, internals, paths users never touch, what --help shows; dev setup in AGENTS.md; tables only to compare. Skills and AGENTS.md: rules, commands, examples; count tokens. No `·` separators.

- README.md changes only when the user asks; when asked, keep the GIFs and cut prose.
- Say what the product does for the reader; never explain a dependency's concepts (a Bend-based tool doesn't explain what laws or theorems are).
- Voice: plain statements of fact in the third person, like HVM2's README. First sentence defines the thing: "<Name> is a <noun phrase>" (HVM2: "a massively parallel Interaction Combinator evaluator"). Then what it does, in nouns and present-tense verbs.
- No slogans, taglines, eras, promises or superlatives; no "you"; no adverbs that vouch for the text (truly, truthfully, simply, seamlessly). A claim is measurable, checkable or linked, or it is cut.
- State status and limits as plainly as features: unfinished parts, unsupported platforms, what it is not for.
- The repository description, README first sentence and site title say the same thing; change them together.
- No negatives: never tell the reader what they don't need to do; list only steps that exist.
- No comparisons to other products outside Credits.
- None of the patterns in https://en.wikipedia.org/wiki/Wikipedia:Signs_of_AI_writing.
- Delegating writing: paste this section verbatim into the brief; never paraphrase it.
- Show user-facing text (README, website) to the user before pushing.

## Change hygiene

- One logical change per commit or PR.
- Dependency changes regenerate `Cargo.lock` in the same change. A new dependency needs a reason; `make deny` stays clean.
- Every change to the settings schema ships the migration of the values earlier releases wrote (`crates/eukhe-core/src/settings/migrate.rs`), covered by `crates/eukhe-core/tests/settings_releases.rs` (store the new schema: `EUKHE_BLESS_SETTINGS=1 cargo test -p eukhe-core --test settings_releases`).
- crossterm comes from the fork `gildrb/crossterm` (branch `eukhe-<version>`, its `PATCHES.md`), pinned by commit in the root `Cargo.toml` `[patch.crates-io]`, the only git source `.config/deny.toml` allows. A crossterm change is a commit there with its test and a `PATCHES.md` entry, then a new tag (`eukhe-<version>-<n>`) and a bumped `rev` here, with `Cargo.lock` and the hash in `nix/source.nix`.
- A change that forces edits across many crate internals: fix the boundary instead.

## Tests

- Whole-object equality over field-by-field checks.
- No tests for statically defined values. No negative tests for removed logic.
- Bug fix: a regression test that fails without the fix.
- Wait for observable readiness; no fixed sleeps or retry loops. Give a reason at any disabled test. Isolated ports and temp paths; restore shared state.
- Clean environment (inherited `EUKHE_*` makes test daemons write into real `~/.eukhe`): `env -i HOME="$HOME" PATH="$PATH" USER="$USER" LANG="$LANG" cargo nextest run --workspace`.
- Tests run under nextest (`.config/nextest.toml`), one process per test. An integration test that starts a daemon, pty, kitty probe, ACP or real kernel is an e2e suite, named `*_e2e` (nightly only). Tests that must not run at once share a nextest test group there: an in-process lock no longer serializes tests.
- Laws are the first tests. Layout (Bend Bank, by size; `gate.py` L9-layout): `LAWS.bend` and `PROOF.bend` import only. Laws: `laws/<area>.bend` (area = the `bend/` module its laws call; `ffi_<x>` counts as `<x>`), shared spec helpers `laws/base.bend`, fills `def <Area>.<law>`. Proofs: `proof/<area>/<law>.bend`, lemmas shared in an area `proof/<area>/base.bend`, across areas the files under `proof/base/`. Code: `bend/`, only the code the laws import (models, `ffi_*` entries, generated `core.bend`). A rule with a Bend model runs as the compiled model: entry `bend/ffi_<area>.bend` (wire format of `bend/wire.bend`, `crates/eukhe-bend/WIRE.md`), called through `eukhe-bend` (`eukhe_bend::call` or a `Stepper`). No Rust copy of a rule remains: Rust gathers the facts, does the IO and acts on the entry's answer; the laws are about the compiled entries (bytes in, bytes out) and tie each entry to its model (`*_is_model`, `*_refines`). No Rust-vs-Bend differential (bridge) tests: the Rust around an entry (threads, timers, files) is tested by plain Rust tests that run through the entry. `make bend-core` regenerates `bend/core.bend`, `crates/eukhe-bend/c/core.c`, `src/entries.rs` (never hand-edit; `make bend-core-check` fails when stale). No law or proof outside `laws/`, `proof/` and the two indexes: `.github/scripts/check_laws_wired.py` fails otherwise.
- `LAWS.lock` (`make lock`: the proofs the change reaches, then `gate.py --lock-only --lock --code 'bend/*' --freeze 'spec/**/*.md' --freeze 'spec/**/*.bend'` of the bend skill at the commit `.github/scripts/toolchain.env` pins, `.github/scripts/pinned_skill.py`; seconds to minutes) freezes the laws, the defs they reach and every file under `spec/`, and is committed with them. The agent re-locks in the same commit as a law change, without asking; the commit message names each added, changed or removed law. The lock keeps those flags (`LOCK_FLAGS` of `.github/scripts/ci_local.py`): a bare `gate.py . --lock-only` shows no error, and other `--code`, `--spec` or `--freeze` flags are an error. A bump of `BEND_SKILL_REV` is its own commit, re-locked in it when the lock format changes.

## Lints

- Zero warnings: fmt, clippy, tests at `-D warnings`. A new lint family only with every current site fixed in the same change.
- Explain each `#[allow(...)]` next to it; keep it narrow. Advisory ignores in `.config/deny.toml` need a reason and a review date.

## Critical path

First paint and every frame the user waits on never block on disk sync or background bookkeeping.

- eukhe is fully local. Only outbound traffic:
  - the model request to the user's configured provider, and its auth (explicit login, cloud credential metadata);
  - the model lists of the signed-in providers on `eukhe model refresh` and `/models refresh` (each provider's own listing endpoint);
  - the plan usage endpoint of a logged-in provider (Anthropic `api.anthropic.com/api/oauth/usage`, ChatGPT `chatgpt.com/backend-api/wham/usage`, GitHub `api.<domain>/copilot_internal/user`), only on `eukhe usage` (runs read the quota the provider's responses report);
  - user-configured MCP servers;
  - the Signal service, only while `eukhe gateway` runs (through the user's signal-cli);
  - pinned model files from Hugging Face on `eukhe tiny-models download` (each checked against its pinned sha256 before install);
  - the Python kernel's pinned toolchain, once, at the first kernel start or `eukhe kernel install`: Eukhe's uv release and one standalone CPython from github.com (rlm/kernel-toolchain.json pins versions and sha256; each archive is checked before use), then locked packages from PyPI when a cell first imports one (rlm/requirements-kernel.txt or the project's .eukhe/requirements-kernel.txt: exact versions, uv checks each hash) and the resolution of `eukhe kernel lock`;
  - read-only `ssh://` reads to `ssh.hosts` (through the user's `ssh` and `~/.ssh/config`);
  - npm and git traffic of `eukhe package install` and `eukhe package update`;
  - the newest release of gildrb/eukhe from github.com on `eukhe update` and, in the background, at an interactive start of a writable install of the release installer outside CI and offline mode, unless `update.autoDownload` is off (`release.json`, `SHA256SUMS`, the platform tarball) and `nix/release.json` from main on raw.githubusercontent.com; the tarball is checked against both before install. The start only stages it beside the install; `/restart` switches to it.
  
  No telemetry, automatic catalog fetches, uploads, or automatic model downloads. Nothing is fetched on its own but the kernel's pinned toolchain and its locked packages, and the start's release check (above): pinned or hash-checked, and only when needed.
- Startup work never delays the first paint; slow bookkeeping runs on a background worker. Launch-path changes keep the first frame unblocked.

## Merge gates

- `make check`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace` and the doctests (`cargo test --workspace --doc`; never plain `cargo test`: one process for every test breaks tests that rely on process-wide state, such as the privacy token map), the runtime tests, the release build.
- Before a push: the pre-push hook passes; never bypass hooks. The full gate (`make ci-local`) runs nightly and gates the release.
- `crates/eukhe-ai/src/models_generated.rs` (with `providers/*_models.rs`, `providers/data/*.json`, ported from pi-ai `models.generated.ts`) is the compiled model catalog. Built-in catalog = its union with the bundled snapshot (`eukhe-models` `effective.rs`; laws: `laws/catalog_union.bend`): `.github/scripts/release/models_dev.py` maps the pinned models.dev snapshot (`crates/eukhe-models/catalog/models-dev.json` + `.pin.json`) through `overrides.json` (provider routes, per-model fixes) into the models the compiled catalog lacks; never fetched at runtime. `eukhe-models` adds transport templates pi-ai lacks (`transports.rs` `SUPPLEMENTAL_TRANSPORTS`). `.github/scripts/generate-catalog-fixture.py` refreshes `crates/eukhe-models/tests/fixtures/catalog.v1.json` (`models_dev.py check` fails when it drifts).

## Crates

|Crate|Purpose|Direct workspace dependencies|
|---|---|---|
|`eukhe-types`|Shared wire and domain types|none|
|`eukhe-bend`|Compiled Bend core: every rule with a Bend model, compiled by Bend into `c/core.c` (generated, committed), called through one C entry (`c/shim.c`, `src/ffi.rs`: the only `unsafe`); wire format (`src/wire.rs`, `WIRE.md`); typed rule wrappers over shared vocabulary (`src/rules/`; may depend on `eukhe-types` only)|`eukhe-types`|
|`eukhe-theme`|Single theme source and resolver (TUI, HTML export): theme files, their decoding, the palette, the resolver; its decisions (validation, name resolution, color math) come from the compiled core, passed in as `ThemeRules`|none|
|`eukhe-build-info`|This build's identity (`build.rs`): version (the release, or `<series>-dev`) and source (commit, `.dirty.<hash>`, or `src.<hash>`)|none|
|`eukhe-chord`|Contexts, cancellation, JSON (port of chord)|none|
|`eukhe-tokens`|Token counts with the models' real tokenizers (vocabularies embedded): model → tokenizer, image token pricing, thinking replay pricing, message counting|`eukhe-types`|
|`eukhe-ai`|Providers, model catalog, streaming|`eukhe-types`, `eukhe-bend`, `eukhe-chord`, `eukhe-tokens`|
|`eukhe-durable`|Durable Harness, storage, conversations|`eukhe-types`, `eukhe-bend`, `eukhe-chord`, `eukhe-tokens`, `eukhe-ai`|
|`eukhe-models`|Built-in model catalog (bundled snapshot ∪ compiled catalog), transport pinning|`eukhe-types`, `eukhe-bend`, `eukhe-ai`|
|`eukhe-docs`|Documents: file tag, edit store, read projection, locked writes, hashline edits, grep, glob (port of omp edit)|`eukhe-types`, `eukhe-bend`|
|`eukhe-budget`|Budgets as hard guarantees: the durable ledger of a task's budget (money, tokens, work time, tool calls), one file per session shared by the session tree under a file lock; reserve before spending, settle after, carve for a child, charge in full what a crash left open; every decision from the compiled core (`rules::budget`)|`eukhe-types`, `eukhe-bend`|
|`eukhe-shell`|In-process bash of the `bash` tool: script interpreter, own coreutils (`grep` on ripgrep's engine), per-step effect classes, own-path refusal|`eukhe-types`, `eukhe-bend`|
|`eukhe-desktop`|Desktop computer use: windows, screenshots, accessibility trees with `[ref=eN]` refs, typed input steps with confirmed/unverifiable/refused effects, read and exec tiers, takeover by caller policy; per-OS backends (`macos`, `linux` X11 + AT-SPI) behind a compile-time seam; `unsafe` only in each backend's `ffi` module|none|
|`eukhe-jj`|jj-lib workspaces (worktrees) for one repository: a checkout per agent (`eukhe workspace`), working copies snapshotted on demand, merges that keep conflicts non-blocking, one-operation undo; isolated subagent workspaces (`child_workspace`)|none|
|`eukhe-tiny`|Local tiny models: pinned catalog, `eukhe tiny-models download`, shared worker per model and its election, worker client, role-based model selection|`eukhe-bend`, `eukhe-build-info`|
|`eukhe-tiny-onnx`|Tiny-model worker's ONNX engine (ONNX Runtime loaded at run time): text generation, Whisper speech to text, Kokoro text to speech|`eukhe-tiny`|
|`eukhe-core`|Durable session runtime, tools, skills, kernel, settings, chat memory, tiny-model roles (titles, local judgments)|`eukhe-types`, `eukhe-bend`, `eukhe-theme`, `eukhe-chord`, `eukhe-tokens`, `eukhe-ai`, `eukhe-durable`, `eukhe-models`, `eukhe-docs`, `eukhe-shell`, `eukhe-desktop`, `eukhe-tiny`, `eukhe-jj`|
|`eukhe-sdk`|In-process embedding facade: the engine's session types re-exported, plus `prompt`, `watch` (a conversation's event stream), `available_models`, `new_session_id`, and a session's budget (`set_budget`, `add_budget`, `budget_report`, `watch_budget`, `audit_budget`)|`eukhe-types`, `eukhe-chord`, `eukhe-ai`, `eukhe-durable`, `eukhe-core`|
|`eukhe-daemon`|Supervisor, workers, wire protocol; the `eukhe-daemon` binary is the whole engine image (`supervisor`, `worker`, `tiny-worker`)|`eukhe-types`, `eukhe-bend`, `eukhe-theme`, `eukhe-build-info`, `eukhe-chord`, `eukhe-tokens`, `eukhe-ai`, `eukhe-durable`, `eukhe-core`, `eukhe-docs`, `eukhe-tiny`, `eukhe-tiny-onnx`|
|`eukhe-client`|Daemon-wire client for frontends: supervisor connection and events, direct worker link, build order and replacement verdict (`daemon_build`), saved sessions, the daemon launcher seam and the process launcher (`launcher`: a supervisor command started detached, the replacement verdict applied), the daemon socket path (`paths`)|`eukhe-types`, `eukhe-bend`, `eukhe-build-info`|
|`eukhe-tui`|Terminal UI|`eukhe-types`, `eukhe-bend`, `eukhe-theme`, `eukhe-build-info`, `eukhe-tokens`, `eukhe-client`|
|`eukhe-gateway`|Signal gateway (`eukhe gateway`): phone chat into the CLI session|`eukhe-types`, `eukhe-bend`, `eukhe-client`, `eukhe-tui` (`width::str_width` only)|
|`eukhe-dashboard`|Web dashboard (`eukhe dashboard`): loopback HTTP + WebSocket bridge (pairing token, Host/Origin checks, protocol 3, allowed daemon commands), embedded web app (all of `web/` via `build.rs`; `web/` = committed `make dashboard-ui` output of Vite+ `vp build` from `ui/` (Preact, Radix, StyleX))|`eukhe-types`, `eukhe-bend`, `eukhe-build-info`, `eukhe-client`|
|`eukhe-cli`|`eukhe` binary, composition root|`eukhe-types`, `eukhe-bend`, `eukhe-theme`, `eukhe-build-info`, `eukhe-chord`, `eukhe-ai`, `eukhe-durable`, `eukhe-models`, `eukhe-core`, `eukhe-daemon`, `eukhe-client`, `eukhe-tui`, `eukhe-gateway`, `eukhe-dashboard`, `eukhe-tiny`, `eukhe-tiny-onnx`, `eukhe-jj`|

- Dependencies point from higher to lower crates only. No cycles.
- `eukhe-tui`, `eukhe-dashboard` and `eukhe-gateway` talk to the daemon through `eukhe-client` and render from wire types and events; they do not link the session engine.
- Layering (`.github/scripts/check_crate_layers.py`, in `make ci-fast` and `make ci-local`): only a frontend (`eukhe-tui`, `eukhe-cli`, `eukhe-dashboard`, `eukhe-gateway`) depends on a frontend; `eukhe-client`, `eukhe-tui`, `eukhe-dashboard` and `eukhe-gateway` never link `eukhe-core`, `eukhe-daemon` or `eukhe-durable`, directly or transitively. A crate's own build and dev dependencies count.
- `eukhe-cli` wires crates together; no business logic.

## Reliability

- The daemon is a supervisor: one worker process per active session; workers restart with backoff. Sessions persist as durable storages in `~/.eukhe/sessions/<id>/`, so reattach works after a supervisor restart.
- A storage is an append-only commit log (`main.jsonl`, fsync per commit). Legacy `<id>.jsonl` files are read only; open imports them once. Imports and forks build in a locked staging directory, fsync it, and rename it into place only when nothing is there. A sweep (boot, every 5 minutes) removes staging directories untouched for 24 hours that no live build holds. A delete removes the storage and its legacy file.
- A worker whose supervisor stays unreachable for the lost-exit window (default 5 minutes) exits; work in flight defers the exit by at most one more window. Idle worker: closes its session. Worker with work: records it busy and exits without abort or close; the next supervisor resumes the run from storage. Work is one set for every idle decision: a run, a compaction, a queued input, an admitted run start, a background job, a user bash, an unsettled child or workflow run (a withdrawn input is not work). A worker with work records it busy every 5 minutes, so a long run still revives. An attached client relaunches a lost supervisor within 60 seconds.
- A headless run (`-p`, `--mode json`, `--mode rpc`) hosts its subagents on the daemon at its socket. A supervisor it has to start lives only as long as the run (its stdin is a pipe the run holds; end of file drains it); a daemon already running is kept. The run registers as its children's parent on one supervisor connection (`register_headless_parent`): children message it like a daemon parent, and the connection's close (any exit of the run) stops its resident children.
- A worker's resident RLM children stop when the worker dies. A child that leaves its stop unanswered for the stop grace gets SIGTERM, then its process group's SIGKILL; its session stays, its run declared interrupted.
- An idle shutdown counts only the work a worker reports (the set above); a worker still initializing holds none. A worker that does not answer its quiesce is busy only when its last roster rows report work (a turn, a compaction, a shell, a retry, a wait, running children, background jobs).
- The daemon hello reports `eukhe-build-info::DAEMON_BUILD_ID`. Only an interactive start replaces a daemon, and only an idle daemon of a lower version (`eukhe-client` `daemon_build`). A background client never replaces a daemon. A client never replaces a newer daemon or another build of the same version; it tells the user.
- No stubs, no `todo!()`, no swallowed errors.
