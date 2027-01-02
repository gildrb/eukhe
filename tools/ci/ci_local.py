#!/usr/bin/env python3
"""The CI gates of eukhe. They run only here: GitHub runs no gate. prek
runs fast and pre-push as git hooks (.pre-commit-config.yaml; `make hooks`
installs them); the nightly run (tools/ci/ci_nightly.py) runs the full
gate; releases are explicit via `ci_nightly.py release`.

  ci_local.py fast      `make ci-fast`, the pre-commit gate (< 1 min):
                        Rustfmt and Ruff formatting/lint, the crate layering
                        (tools/ci/check_crate_layers.py), the planned pillar
                        specs against the current tree
                        (tools/ci/check_spec_docs.py), the secrets scan of the
                        staged diff, the embedded JavaScript against its
                        TypeScript sources (when the staged change touches
                        embedded .ts or .js sources), and clippy on the crates
                        the staged change touches.
  ci_local.py pre-push  the pre-push gate (< 5 min), on the pushed commits
                        (PRE_COMMIT_FROM_REF..PRE_COMMIT_TO_REF, from prek),
                        in this worktree: Rustfmt and Ruff formatting/lint, their secrets scan, clippy
                        and the unit tests (nextest profile pre-push: no e2e
                        suite) of the crates they touch, the proofs their
                        Bend change can reach (tools/ci/bend_proofs.py),
                        the embedded JavaScript (as in fast), the dashboard
                        UI (as in full, when they touch
                        src/apps/dashboard/ui/), and the laws against
                        LAWS.lock. No lock: every worktree pushes at any time.
  ci_local.py full      `make ci-local`, the full gate (< 30 min):
                        everything, on the current tree: every test (nextest
                        profile nightly, and the doctests), `bend verification/PROOF.bend
                        --verdict`, the TypeScript SDK (`make sdk-ts`).
  ci_local.py lock      `make lock`: check law wiring and affected proofs
                        since the merge base with origin/main, regenerate
                        and check the compiled core, then write and verify
                        LAWS.lock.

Each gate prints its name; a failed gate prints `ci-<mode>: gate <name>
FAILED` and the script stops with its exit code. The full gate runs the Rust
lane (clippy, tests, the TypeScript SDK) and the other lane (secrets, deny,
laws, the embedded JavaScript, runtime tests, dashboard UI) at the same time;
the second lane's log prints when it ends.

A failed test runs once more (.config/nextest.toml, retries = 1): a pass then
is flaky, named as `  flaky: <test>`, and does not fail the gate (the nightly
summary keeps the names, so the timing bug gets fixed); a second failure
fails it.

The tools and the build environment (cargo-nextest, sccache, Ruff) come from
mise.toml: the script trusts, installs and loads it.

CI_LOCAL_SECRETS_RANGE: the `git log` range that full and pre-push scan for
secrets. Default: origin/main..HEAD.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from fnmatch import fnmatchcase
from pathlib import Path

import ci_pr_crates
import pinned_bend
import pinned_skill
from toolchain import pins

ROOT = Path(__file__).resolve().parents[2]
USAGE = "usage: tools/ci/ci_local.py fast|pre-push|full|lock|sdk-boundary|budget-paths"
MODE = ""

Rows = list[tuple[str, str]]


class Failed(Exception):
  """A step failed with this exit code (bash's `set -e` in a gate)."""

  def __init__(self, code: int) -> None:
    super().__init__(code)
    self.code = code


def exit_code(returncode: int) -> int:
  """A process's exit code as a shell reports it (128 + a signal)."""
  return 128 - returncode if returncode < 0 else returncode


def run(*args: str, env: dict[str, str] | None = None) -> None:
  code = exit_code(subprocess.run(args, env=env).returncode)
  if code:
    raise Failed(code)


def output(*args: str) -> str:
  """The command's stdout without its trailing newlines; Failed when it fails."""
  result = subprocess.run(args, stdout=subprocess.PIPE, text=True)
  if result.returncode:
    raise Failed(exit_code(result.returncode))
  return result.stdout.rstrip("\n")


def make(target: str, env: dict[str, str] | None = None) -> None:
  run("make", "--no-print-directory", target, env=env)


def gate(name: str, step, *args, **kwargs) -> None:
  print(f"==> ci-{MODE}: {name}")
  try:
    step(*args, **kwargs)
  except FileNotFoundError as missing:
    print(f"{missing.filename}: command not found", file=sys.stderr)
    code = 127
  except Failed as failed:
    code = failed.code
  else:
    return
  print(f"ci-{MODE}: gate '{name}' FAILED (exit {code})", file=sys.stderr)
  raise SystemExit(code)


def check_bend() -> None:
  if pinned_bend.find() is None:
    print(pinned_bend.missing(), file=sys.stderr)
    raise Failed(1)


def check_lean() -> None:
  version = pins()["LEAN_VERSION"]
  if shutil.which("lean") is None:
    print(
      f"lean is not installed. bend --verdict needs Lean {version}, the release that tools/ci/toolchain.env pins."
    )
    raise Failed(1)
  found = re.search(
    r"^Lean \(version ([0-9.]*),", output("lean", "--version"), re.MULTILINE
  )
  have = found.group(1) if found else ""
  if have != version:
    print(
      f"lean {have} is installed, but tools/ci/toolchain.env pins Lean {version}. Install Lean {version}."
    )
    raise Failed(1)


def check_tools(*tools: str) -> None:
  missing = [tool for tool in tools if shutil.which(tool) is None]
  if missing:
    print(f"not installed: {' '.join(missing)} (mise.toml and nix develop have them)")
    raise Failed(1)


def change_rows(*args: str) -> Rows:
  """A change as ci_pr_crates.py rows, from `git diff --name-status` with
  the arguments given (--cached, or two commits)."""
  rows = []
  for line in output(
    "git", "diff", "--name-status", "-M", "--no-color", *args
  ).splitlines():
    fields = line.split("\t")
    if fields[0][:1] in ("R", "C"):
      rows.append((fields[2], fields[1]))
    else:
      rows.append((fields[1], ""))
  return rows


def touched(rows: Rows, patterns: tuple[str, ...], skip: tuple[str, ...] = ()) -> bool:
  """Whether a path of the change (either side of a rename) matches one of
  `patterns` (shell globs: `*` matches `/` too) and none of `skip`."""
  return any(
    not any(fnmatchcase(path, pattern) for pattern in skip)
    and any(fnmatchcase(path, pattern) for pattern in patterns)
    for row in rows
    for path in row
  )


def docs_only(paths: list[str]) -> bool:
  """A docs-only change (the hooks skip rule): every path is a Markdown
  file at the repository root. Crates embed their own Markdown, so
  Markdown elsewhere counts as code."""
  paths = [path for path in paths if path]
  return bool(paths) and all(path.endswith(".md") and "/" not in path for path in paths)


GATE_TOOLING = (
  "tools/ci/ci_*",
  "tools/ci/test_ci_*",
  "tools/ci/bend_proofs.py",
  "tools/ci/test_bend_proofs.py",
  "tools/ci/check_spec_docs.py",
  "tools/ci/test_check_spec_docs.py",
)
OUTSIDE_CRATES = (
  ".github/*",
  "tools/nix/*",
  "verification/spec/*",
  ".config/nextest.toml",
  "mise.toml",
  ".pre-commit-config.yaml",
  ".gitleaks.toml",
  "AGENTS.md",
  "Makefile",
  "flake.nix",
  "flake.lock",
  "verification/LAWS.bend",
  "verification/PROOF.bend",
  "verification/LAWS.lock",
  "verification/laws/*",
  "verification/proof/*",
)


def outside_crates(path: str) -> bool:
  if any(fnmatchcase(path, pattern) for pattern in GATE_TOOLING):
    return True
  if path in ci_pr_crates.TEST_INPUTS:
    return False
  return path == "" or any(fnmatchcase(path, pattern) for pattern in OUTSIDE_CRATES)


BEND_INPUTS = (
  "*.bend",
  "verification/bridge/*",
  "verification/bend/*",
  "tools/ci/bend_core.py",
  "tools/ci/bend_proofs.py",
  "tools/ci/check_laws_wired.py",
  "tools/ci/pinned_bend.py",
  "tools/ci/toolchain.env",
  "tools/ci/toolchain.py",
)


def select_crates(rows: Rows) -> list[str]:
  """The crates a change touches and their reverse dependencies
  (tools/ci/ci_pr_crates.py), as cargo arguments: `-p <crate>` each,
  or `--workspace` for a path outside the known package roots. Empty for no
  change, a docs-only change, or paths no crate builds or tests from."""
  if not rows:
    print("no change")
    return []
  if docs_only([path for row in rows for path in row]):
    print("docs-only change (Markdown at the root)")
    return []
  kept = [
    (path, old)
    for path, old in rows
    if not (outside_crates(path) and outside_crates(old))
  ]
  if not kept:
    print("no crate builds or tests from the changed paths")
    return []
  crates = ci_pr_crates.select_crates(kept)
  ci_pr_crates.write_outputs(crates, "/dev/null")
  if not crates:
    return ["--workspace"]
  return [arg for crate in crates for arg in ("-p", crate)]


def clippy_touched(rows: Rows) -> None:
  selected = select_crates(rows)
  if not selected:
    print("clippy skipped")
    return
  run("cargo", "clippy", *selected, "--all-targets", "--locked", "--", "-D", "warnings")
  if "--workspace" in selected or "eukhe-sdk" in selected:
    sdk_boundary()


def sdk_boundary() -> int:
  artifacts = output(
    "cargo",
    "check",
    "--locked",
    "-p",
    "eukhe-sdk",
    "--lib",
    "--message-format=json-render-diagnostics",
  )
  dependencies = set()
  sdk = None
  for msg in map(json.loads, artifacts.splitlines()):
    if msg["reason"] != "compiler-artifact" or msg["target"]["kind"] == [
      "custom-build"
    ]:
      continue
    for filename in msg["filenames"]:
      path = Path(filename)
      dependencies.add(path.parent)
      if msg["target"]["name"] == "eukhe_sdk" and path.suffix == ".rmeta":
        sdk = path
  if sdk is None:
    print("Missing eukhe-sdk compiler metadata", file=sys.stderr)
    raise Failed(1)
  member_probes = (
    "session.harness();",
    "session.deps();",
    "session.budget();",
    "session.registry();",
    "session.turn_snapshots();",
    "session.state_tree();",
    "main.commit(|_| async { Ok(()) }, cx);",
    "root.commit(|_| async { Ok(()) }, cx);",
  )
  export_probes = (
    "use eukhe_sdk::acceptance_exit_code;",
    "use eukhe_sdk::acceptance_state;",
    "use eukhe_sdk::AgentEventStream;",
    "use eukhe_sdk::BudgetGate;",
    "use eukhe_sdk::fork_session;",
    "use eukhe_sdk::Harness;",
    "use eukhe_sdk::HarnessCell;",
    "use eukhe_sdk::HostDeps;",
    "use eukhe_sdk::HostRequestRegistry;",
    "use eukhe_sdk::import_legacy_session;",
    "use eukhe_sdk::main_conversation;",
    "use eukhe_sdk::OpenedSession;",
    "use eukhe_sdk::seed_acceptance;",
    "use eukhe_sdk::set_acceptance;",
    "use eukhe_sdk::set_main_conversation;",
    "use eukhe_sdk::sweep_stale_staging_dirs;",
    "use eukhe_sdk::watch_acceptance_updates;",
  )
  probes = (*member_probes, *export_probes)
  allowed = {
    **{probe: {"E0599", "E0624"} for probe in member_probes},
    **{probe: {"E0432", "E0603"} for probe in export_probes},
  }
  consumer = "\n".join(
    (
      "pub fn embed(session: &eukhe_sdk::EukheSession) {",
      "let main: eukhe_sdk::Conversation = session.main();",
      "let root = session.root();",
      "let cx = &*eukhe_sdk::context::BACKGROUND_CONTEXT;",
      *member_probes,
      "}",
      *export_probes,
    )
  )
  result = subprocess.run(
    [
      os.environ.get("RUSTC", "rustc"),
      "--edition=2021",
      "--crate-type=lib",
      "--emit=metadata=-",
      "--error-format=json",
      "--extern",
      f"eukhe_sdk={sdk}",
      *(f"-Ldependency={directory}" for directory in sorted(dependencies)),
      "-",
    ],
    input=consumer,
    text=True,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.PIPE,
  )
  denied = set()
  for message in map(json.loads, result.stderr.splitlines()):
    if message["level"] != "error":
      continue
    code = (message["code"] or {}).get("code")
    primary = [span for span in message["spans"] if span["is_primary"]]
    if not primary and not code and message["message"].startswith("aborting due to "):
      continue
    if not primary:
      print(message["rendered"], file=sys.stderr)
      raise Failed(1)
    for span in primary:
      probe = span["text"][0]["text"] if span["text"] else None
      if code not in allowed.get(probe, ()):
        print(message["rendered"], file=sys.stderr)
        raise Failed(1)
      denied.add(probe)
  missing = [probe for probe in probes if probe not in denied]
  if result.returncode != 1 or missing:
    print("SDK storage boundary failed:", *missing, file=sys.stderr)
    raise Failed(1)
  return 0


def unit_targets(selected: list[str]) -> list[str]:
  """The cargo target arguments of the unit tests of the packages
  `selected` names: --lib, --bins, and --test for each integration test
  target that is not an e2e suite (named *_e2e, .config/nextest.toml). The
  e2e binaries that pre-push does not run are not built either."""
  want = {arg for arg in selected if arg not in ("-p", "--workspace")}
  metadata = json.loads(
    output("cargo", "metadata", "--no-deps", "--format-version", "1", "--locked")
  )
  targets = ["--lib", "--bins"]
  for package in metadata["packages"]:
    if want and package["name"] not in want:
      continue
    for target in package["targets"]:
      if (
        "test" in target["kind"]
        and target.get("test", True)
        and not target["name"].endswith("_e2e")
      ):
        targets += ["--test", target["name"]]
  return targets


def budget_paths() -> int:
  with tempfile.TemporaryDirectory() as scratch:
    checker = str(Path(scratch) / "check_budget_paths")
    run(
      "rustc",
      "--edition=2021",
      "-Dwarnings",
      "tools/ci/check_budget_paths.rs",
      "-o",
      checker,
    )
    run(checker)
  return 0


def tests_touched(rows: Rows) -> None:
  selected = select_crates(rows)
  if not selected:
    print("tests skipped")
    return
  run(
    "cargo",
    "nextest",
    "run",
    *selected,
    *unit_targets(selected),
    "--locked",
    "--profile",
    "pre-push",
    "--no-tests=pass",
    env=clean_env(),
  )


OWN_TYPESCRIPT = ("src/protocol/sdk/ts/*",)


def embedded_js(rows: Rows) -> None:
  """The embedded JavaScript against its TypeScript sources (`make
  embedded-js-check`: src/apps/dashboard/ui/scripts/embedded-js.ts),
  when a change touches a .ts or .js file in a package area (outside
  OWN_TYPESCRIPT), a tsconfig.json there, or the dashboard UI's locked
  packages (the generator's tools)."""
  sources = (
    *(
      f"{area}/{pattern}"
      for area in ci_pr_crates.AREAS
      for pattern in ("*.ts", "*.js", "*/tsconfig.json")
    ),
    "src/apps/dashboard/ui/package-lock.json",
  )
  if not touched(rows, sources, skip=OWN_TYPESCRIPT):
    print("embedded js skipped: no TypeScript source or generated file changed")
    return
  make("embedded-js-check")


def proofs(rows: Rows, base: str) -> None:
  """The proofs a Bend change can reach (tools/ci/bend_proofs.py:
  the proof files whose import closure holds a changed file), from the
  commit `base`."""
  if not touched(rows, BEND_INPUTS):
    print("proofs skipped: no Bend input changed")
    return
  run("python3", "tools/ci/check_laws_wired.py")
  run("python3", "tools/ci/bend_core.py", "check")
  run("python3", "tools/ci/bend_proofs.py", "--base", base)


LOCK_FLAGS = (
  "--code",
  "bend/*",
  "--freeze",
  "spec/**/*.md",
  "--freeze",
  "spec/**/*.bend",
)
LOCK_INPUTS = (
  "verification/LAWS.bend",
  "verification/LAWS.lock",
  "verification/laws/*",
  "verification/spec/*",
  "tools/ci/pinned_skill.py",
  "tools/ci/toolchain.env",
  "tools/ci/toolchain.py",
)


def bend_skill() -> str:
  try:
    return str(pinned_skill.skill_dir())
  except pinned_skill.Unpinned as error:
    print(error, file=sys.stderr)
    raise Failed(1) from None


def check_laws_lock(skill: str) -> None:
  if not (ROOT / "verification/LAWS.lock").is_file():
    print("verification/LAWS.lock is missing", file=sys.stderr)
    raise Failed(1)
  run(
    "python3",
    f"{skill}/scripts/gate.py",
    "verification",
    "--lock-only",
    *LOCK_FLAGS,
  )


def laws_lock(rows: Rows) -> None:
  if not touched(rows, LOCK_INPUTS):
    print("lock skipped: no law or lock changed")
    return
  check_laws_lock(bend_skill())


def relock() -> None:
  skill = bend_skill()
  run("python3", "tools/ci/check_laws_wired.py")
  run(
    "python3",
    "tools/ci/bend_proofs.py",
    "--base",
    output("git", "merge-base", "HEAD", "origin/main"),
  )
  run("python3", "tools/ci/bend_core.py", "generate")
  run("python3", "tools/ci/bend_core.py", "check")
  run(
    "python3",
    f"{skill}/scripts/gate.py",
    "verification",
    "--lock-only",
    "--lock",
    *LOCK_FLAGS,
  )
  check_laws_lock(skill)


def secrets_staged() -> None:
  if shutil.which("gitleaks") is None:
    print(
      "gitleaks is not installed: the staged diff is not scanned (the pre-push gate scans the pushed commits)"
    )
    return
  run(
    "gitleaks",
    "git",
    "--pre-commit",
    "--staged",
    "--redact",
    "--no-banner",
    "--config",
    ".gitleaks.toml",
    ".",
  )


def secrets_range(log_range: str) -> None:
  check_tools("gitleaks")
  print(f"scanning: {log_range}")
  run(
    "gitleaks",
    "git",
    "--redact",
    "--no-banner",
    "--config",
    ".gitleaks.toml",
    f"--log-opts={log_range}",
    ".",
  )


def tee(*args: str) -> str:
  """Run the command with its stdout printed as it comes and returned."""
  with subprocess.Popen(
    args, stdout=subprocess.PIPE, text=True, errors="replace"
  ) as process:
    lines = []
    for line in process.stdout:
      sys.stdout.write(line)
      lines.append(line)
  if process.returncode:
    raise Failed(exit_code(process.returncode))
  return "".join(lines)


def proved(out: str) -> None:
  if "ALL PROOFS CHECK" not in out.split("\n"):
    raise Failed(1)


def laws() -> None:
  run("python3", "tools/ci/check_laws_wired.py")
  run("python3", "tools/ci/bend_core.py", "check")
  proved(tee("bend", "verification/PROOF.bend"))
  proved(tee("bend", "verification/PROOF.bend", "--verdict"))


def dashboard_ui() -> None:
  make("dashboard-ui")
  run("git", "diff", "--exit-code", "--stat", "--", "src/apps/dashboard/web")
  if output("git", "status", "--porcelain", "--", "src/apps/dashboard/web"):
    raise Failed(1)


def dashboard_ui_changed(rows: Rows) -> None:
  """The dashboard UI gate of full (format, lint, tests, build, and the
  committed web/ matching the build), when a change touches
  src/apps/dashboard/ui/."""
  if not touched(rows, ("src/apps/dashboard/ui/*", "src/engine/assets/export-html/*")):
    print("dashboard ui skipped: no UI inputs changed")
    return
  dashboard_ui()


def nix_vendor_changed(rows: Rows) -> None:
  """The source build's vendored dependencies (make nix-vendor), when a
  change touches Cargo.lock, the flake or tools/nix/: a git dependency moved
  without its hash in tools/nix/source.nix fails here, not in a user's build."""
  if touched(rows, ("Cargo.lock", "flake.nix", "flake.lock", "tools/nix/*")):
    make("nix-vendor")
    return
  print("nix vendor skipped: Cargo.lock, the flake and tools/nix/ are unchanged")


BUILD_SETTINGS = (
  "CARGO_*",
  "RUSTUP_*",
  "RUSTFLAGS",
  "RUSTDOCFLAGS",
  "RUSTC_WRAPPER",
  "SCCACHE_*",
  "TMPDIR",
)


def clean_env() -> dict[str, str]:
  """The test environment is clean (AGENTS.md: inherited EUKHE_* variables
  would point test daemons at real state), except for the build settings
  (cargo's, rustup's, sccache's; mise.toml), so the tests reuse the build
  the other gates made."""
  env = {
    "HOME": os.environ["HOME"],
    "PATH": os.environ["PATH"],
    "USER": os.environ.get("USER", ""),
    "LANG": os.environ.get("LANG") or "C.UTF-8",
    "BEND_NO_TELEMETRY": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_CONFIG_SYSTEM": "/dev/null",
    "GIT_CONFIG_NOSYSTEM": "1",
  }
  env.update(
    (name, value)
    for name, value in os.environ.items()
    if any(fnmatchcase(name, pattern) for pattern in BUILD_SETTINGS)
  )
  return env


def workspace_tests() -> None:
  """Every test: nextest profile nightly (every binary at once on one
  build; the e2e suites and the self-serializing tests in their test
  groups, .config/nextest.toml), then the doctests, which nextest does not
  run. The flaky tests (a failure, then a pass on the retry) are named
  from the JUnit report."""
  env = clean_env()
  venv = Path.cwd() / "target" / "acceptance-venv"
  run(
    "uv",
    "sync",
    "--no-config",
    "--locked",
    "--only-group",
    "acceptance",
    "--python",
    "3.14",
    "--project",
    "src/runtime/kernel",
    env={**env, "UV_PROJECT_ENVIRONMENT": str(venv)},
  )
  env["PATH"] = f"{venv / 'bin'}{os.pathsep}{env['PATH']}"
  code = exit_code(
    subprocess.run(
      ["cargo", "nextest", "run", "--workspace", "--locked", "--profile", "nightly"],
      env=env,
    ).returncode
  )
  junit = Path("target/nextest/nightly/junit.xml")
  if junit.is_file():
    for case in ET.parse(junit).iter("testcase"):
      if case.find("flakyFailure") is not None or case.find("flakyError") is not None:
        print(f"  flaky: {case.get('classname')} {case.get('name')}")
  if code:
    raise Failed(code)
  run("cargo", "test", "--workspace", "--doc", "--locked", env=clean_env())


def sdk_ts() -> None:
  """The TypeScript SDK (`make sdk-ts`) in the tests' clean environment:
  its e2e starts eukhe agents, which an inherited EUKHE_* would point at
  real state. After the tests: the eukhe it builds reuses their build."""
  run("make", "--no-print-directory", "sdk-ts", env=clean_env())


def run_parallel_groups(groups: list[tuple[str, object]]) -> None:
  """Run independent gate groups in forked children, printing each log in order."""
  children: list[tuple[str, int, object]] = []
  sys.stdout.flush()
  sys.stderr.flush()
  for label, steps in groups:
    log = tempfile.TemporaryFile(mode="w+", errors="replace")
    pid = os.fork()
    if pid == 0:
      code = 1
      try:
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        with open(os.devnull) as devnull:
          os.dup2(devnull.fileno(), 0)
        os.dup2(log.fileno(), 1)
        os.dup2(log.fileno(), 2)
        code = lane(steps)
      finally:
        sys.stdout.flush()
        sys.stderr.flush()
        os._exit(code)
    children.append((label, pid, log))
  first_error = 0
  for label, pid, log in children:
    code = exit_code(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
    print(f"==> ci-{MODE}: {label} log")
    log.seek(0)
    shutil.copyfileobj(log, sys.stdout)
    log.close()
    if code and not first_error:
      first_error = code
  if first_error:
    raise SystemExit(first_error)


def side_lane() -> None:
  def secrets_and_deny() -> None:
    gate(
      "secrets",
      secrets_range,
      os.environ.get("CI_LOCAL_SECRETS_RANGE") or "origin/main..HEAD",
    )
    gate("deny", make, "deny")

  def nix_gates() -> None:
    gate("nix-test", make, "nix-test")
    gate("nix-vendor", make, "nix-vendor")

  def ui_gates() -> None:
    gate("embedded js", make, "embedded-js-check")
    gate("dashboard-ui", dashboard_ui)

  run_parallel_groups(
    [
      ("secrets, deny", secrets_and_deny),
      ("laws", lambda: gate("laws", laws)),
      (
        "runtime-test",
        lambda: gate("runtime-test", make, "runtime-test", env=clean_env()),
      ),
      ("nix-test, nix-vendor", nix_gates),
      ("embedded js, dashboard-ui", ui_gates),
    ]
  )


def lane(steps) -> int:
  """Run `steps` as one lane: the exit code of its first failed gate, else 0."""
  try:
    steps()
  except SystemExit as stop:
    return stop.code if isinstance(stop.code, int) else 1
  return 0


def rust_lane() -> None:
  gate(
    "clippy",
    run,
    "cargo",
    "clippy",
    "--workspace",
    "--all-targets",
    "--locked",
    "--",
    "-D",
    "warnings",
  )
  gate("SDK storage boundary", sdk_boundary)
  gate("test", workspace_tests)
  gate("sdk-ts", sdk_ts)


def full() -> int:
  os.environ["CARGO_INCREMENTAL"] = "0"
  start = time.monotonic()
  gate(
    "tools",
    check_tools,
    "cargo",
    "cargo-nextest",
    "uv",
    "node",
    "npm",
    "python3",
    "cargo-deny",
    "jq",
  )
  gate("bend version", check_bend)
  gate("lean version", check_lean)
  gate("fmt", make, "fmt")
  gate("provider budget paths", budget_paths)
  gate("crate layers", run, "python3", "tools/ci/check_crate_layers.py", ".")
  gate("spec docs", run, "python3", "tools/ci/check_spec_docs.py", ".")
  log = tempfile.TemporaryFile(mode="w+", errors="replace")
  sys.stdout.flush()
  sys.stderr.flush()
  side = os.fork()
  if side == 0:
    code = 1
    try:
      signal.signal(signal.SIGINT, signal.SIG_DFL)
      with open(os.devnull) as devnull:
        os.dup2(devnull.fileno(), 0)
      os.dup2(log.fileno(), 1)
      os.dup2(log.fileno(), 2)
      code = lane(side_lane)
    finally:
      sys.stdout.flush()
      sys.stderr.flush()
      os._exit(code)
  rust_code = lane(rust_lane)
  side_code = exit_code(os.waitstatus_to_exitcode(os.waitpid(side, 0)[1]))
  print(
    "==> ci-full: secrets, deny, laws, runtime-test, nix-test, nix-vendor, embedded js, dashboard-ui log"
  )
  log.seek(0)
  shutil.copyfileobj(log, sys.stdout)
  log.close()
  print(f"ci-full: {int(time.monotonic() - start)}s")
  if rust_code or side_code:
    print("ci-full: FAILED (the failed gates are named above)", file=sys.stderr)
    return 1
  print("ci-full: every gate passed")
  return 0


def push_test_key(base: str, to: str, rows: Rows) -> str | None:
  if output("git", "rev-parse", "HEAD") != to or output(
    "git",
    "status",
    "--porcelain",
    "--untracked-files=normal",
    "--ignore-submodules=none",
  ):
    return None
  inputs = [
    str(ROOT),
    base,
    to,
    rows,
    clean_env(),
    output("rustc", "-vV"),
    output("cargo", "nextest", "--version"),
  ]
  return hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()


def push_tests(rows: Rows, base: str, to: str) -> None:
  scope = os.environ.pop("EUKHE_PUSH_SCOPE", None)
  if not scope or os.environ.get("PRE_COMMIT_REMOTE_BRANCH") != "refs/heads/main":
    tests_touched(rows)
    return
  key = push_test_key(base, to, rows)
  if key and (Path(scope) / key).is_dir():
    print("touched tests passed for this range earlier in this push")
    return
  tests_touched(rows)
  if key and key == push_test_key(base, to, rows):
    (Path(scope) / key).mkdir()


def pre_push() -> int:
  to = os.environ.get("PRE_COMMIT_TO_REF")
  if not to:
    print(
      "PRE_COMMIT_TO_REF is unset: prek gives it in the pre-push hook", file=sys.stderr
    )
    return 1
  start = os.environ.get("PRE_COMMIT_FROM_REF", "")
  for name in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
    os.environ.pop(name, None)
  pushed = subprocess.run(
    ["git", "rev-parse", f"{to}^{{commit}}"], stdout=subprocess.PIPE, text=True
  ).stdout.strip()
  if output("git", "rev-parse", "HEAD") != pushed:
    head = output("git", "rev-parse", "--short=12", "HEAD")
    print(
      f"pre-push: the push sends {to[:12]}, but this worktree is at {head}. Push from a worktree at the pushed commit.",
      file=sys.stderr,
    )
    return 1
  if (
    start
    and not re.fullmatch("0+", start)
    and subprocess.run(
      ["git", "cat-file", "-e", f"{start}^{{commit}}"], stderr=subprocess.DEVNULL
    ).returncode
    == 0
  ):
    base = start
  else:
    base = output(
      "git",
      "merge-base",
      to,
      f"{os.environ.get('PRE_COMMIT_REMOTE_NAME') or 'origin'}/main",
    )
  rows = change_rows(base, to)
  print(f"pre-push: {base[:12]}..{to[:12]}")
  gate("bend version", check_bend)
  gate("fmt", make, "fmt")
  gate("secrets", secrets_range, f"{base}..{to}")
  branch = os.environ.get("PRE_COMMIT_REMOTE_BRANCH", "")
  if branch and branch != "refs/heads/main":
    print(
      f"pre-push: {branch} is not main: clippy, proofs, lock and tests run when it merges into main"
    )
    return 0
  gate("provider budget paths", budget_paths)
  gate("crate layers", run, "python3", "tools/ci/check_crate_layers.py", ".")
  gate("spec docs", run, "python3", "tools/ci/check_spec_docs.py", ".")
  gate("clippy (touched crates)", clippy_touched, rows)
  gate("proofs", proofs, rows, base)
  gate("embedded js", embedded_js, rows)
  gate("dashboard ui", dashboard_ui_changed, rows)
  gate("nix vendor", nix_vendor_changed, rows)
  gate("laws lock", laws_lock, rows)
  gate("tests (touched crates)", push_tests, rows, base, pushed)
  return 0


def fast() -> int:
  rows = change_rows("--cached")
  gate("bend version", check_bend)
  gate("fmt", make, "fmt")
  gate("crate layers", run, "python3", "tools/ci/check_crate_layers.py", ".")
  gate("spec docs", run, "python3", "tools/ci/check_spec_docs.py", ".")
  gate("secrets", secrets_staged)
  gate("embedded js", embedded_js, rows)
  gate("clippy (touched crates)", clippy_touched, rows)
  return 0


def lock() -> int:
  gate("bend version", check_bend)
  gate("relock", relock)
  return 0


def load_mise() -> None:
  """The tools and the build environment of mise.toml, trusted and installed."""
  if not Path("mise.toml").is_file() or shutil.which("mise") is None:
    return
  run("mise", "trust", "--quiet", "mise.toml")
  run("mise", "install", "--quiet")
  os.environ.update(json.loads(output("mise", "env", "--json")))


def main() -> int:
  global MODE
  sys.stdout.reconfigure(line_buffering=True)
  sys.stderr.reconfigure(line_buffering=True)
  if len(sys.argv) < 2 or not sys.argv[1]:
    print(USAGE, file=sys.stderr)
    return 1
  MODE = sys.argv[1]
  modes = {
    "fast": fast,
    "pre-push": pre_push,
    "full": full,
    "lock": lock,
    "sdk-boundary": sdk_boundary,
    "budget-paths": budget_paths,
  }
  if MODE not in modes:
    print(USAGE, file=sys.stderr)
    return 2
  os.chdir(ROOT)
  load_mise()
  os.environ.pop("RUSTUP_TOOLCHAIN", None)
  os.environ["BEND_NO_TELEMETRY"] = "1"
  bend = pinned_bend.find()
  if bend is not None:
    os.environ["PATH"] = f"{os.path.dirname(bend)}:{os.environ['PATH']}"
    os.environ["BEND_BIN"] = bend
  return modes[MODE]()


if __name__ == "__main__":
  try:
    raise SystemExit(main())
  except Failed as failed:
    raise SystemExit(failed.code) from None
  except KeyboardInterrupt:
    raise SystemExit(130) from None
