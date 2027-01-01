#!/usr/bin/env python3
"""The check gate and explicit release gate of eukhe.

  ci_nightly.py check   check the latest origin/main once, without publishing.
  ci_nightly.py check-status  the result of the last check.

  ci_nightly.py run     the full gate (`make ci-local`) on origin/main, in
                        the gate worktree (<repo>-ci beside the main
                        checkout: a path under .git hides the tests from
                        vitest and makes test socket paths too long). Never
                        starts a release; the nightly timer keeps calling it
                        as a compatibility alias for check.
  ci_nightly.py release the explicit manual release: refresh the catalog,
                        reuse a successful full gate on the exact candidate
                        and gate inputs or run it, then package Linux x64,
                        stage a draft and dispatch eukhe-release.yml.
  ci_nightly.py status  the result of the last run.

Each run appends its result to ~/.eukhe/ci/nightly.log: one line with the
time, the commit and the result, and for a failure the failed gates and test
units. The full output of the last run is ~/.eukhe/ci/nightly-last.log. A
commit that already has an eukhe-v* tag is not run again. The
nix/release.json commit a release adds on main is never released itself
(eukhe-release.yml refuses it): the commit under it is the one run. One run
at a time (flock on <git common dir>/eukhe-ci-nightly.lock).
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import locale
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = os.path.normpath(
  os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
)
USAGE = "usage: tools/ci/ci_nightly.py check|check-status|push-main|release|run|status"
STATE = Path.home() / ".eukhe" / "ci"
CHECK = sys.argv[1:2] in (["check"], ["check-status"])
RELEASE = sys.argv[1:2] == ["release"]
PREFIX = "check" if CHECK else "nightly"
SUMMARY = STATE / f"{PREFIX}.log"
LAST = STATE / f"{PREFIX}-last.log"
GATE_RECORD = STATE / "full-gate.json"
RECORD = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T")
FAILED = re.compile(r"gate '.*' FAILED|^ +(TRY 2 )?FAIL \[|^test .* FAILED$|^  flaky: ")
FLAKY = re.compile(r"^  flaky: ")


def git(*args: str) -> str:
  """git's stdout without its trailing newlines; raises when git fails."""
  return subprocess.run(
    ["git", *args], stdout=subprocess.PIPE, text=True, check=True
  ).stdout.rstrip("\n")


def tee(lines: list[str]) -> None:
  """Print the lines and append them to the summary."""
  text = "".join(f"{line}\n" for line in lines)
  sys.stdout.write(text)
  with SUMMARY.open("a", encoding="utf-8") as summary:
    summary.write(text)


def matching(pattern: re.Pattern[str]) -> list[str]:
  """The lines of the last run's output that match, as `grep -E`."""
  with LAST.open(encoding="utf-8", errors="replace") as log:
    return [line.rstrip("\n") for line in log if pattern.search(line.rstrip("\n"))]


def sorted_unique(lines: list[str]) -> list[str]:
  """`sort -u` in the locale's collation."""
  locale.setlocale(locale.LC_COLLATE, "")
  return sorted(set(lines), key=locale.strxfrm)


def status() -> int:
  if not SUMMARY.is_file() or SUMMARY.stat().st_size == 0:
    print(f"no {PREFIX} run yet ({SUMMARY} is empty)")
    return 0
  lines = SUMMARY.read_text(encoding="utf-8", errors="replace").split("\n")
  if lines[-1] == "":
    lines.pop()
  record: list[str] = []
  for line in lines:
    if RECORD.match(line):
      record = []
    record.append(line)
  sys.stdout.write("".join(f"{line}\n" for line in record))
  return 0


def gate_inputs(worktree: str, sha: str, env: dict[str, str]) -> dict | None:
  """Identify the candidate and inputs used by the full gate on this machine."""
  if git("-C", worktree, "status", "--porcelain"):
    return None
  paths = ("mise.toml", "rust-toolchain.toml", "tools/ci/toolchain.env")
  try:
    sources = {
      path: hashlib.sha256((Path(worktree) / path).read_bytes()).hexdigest()
      for path in paths
    }
    machine = Path("/etc/machine-id").read_text(encoding="utf-8").strip()
  except OSError:
    return None
  if not machine:
    return None
  return {
    "sha": sha,
    "gate": "make ci-local",
    "sources": sources,
    "machine": hashlib.sha256(machine.encode()).hexdigest(),
    "host": os.uname().nodename,
    "environment": hashlib.sha256(
      json.dumps(
        {
          key: value
          for key, value in env.items()
          if key == "CI_LOCAL_SECRETS_RANGE"
          or key in ("CC", "CXX", "CFLAGS", "LDFLAGS", "NODE_OPTIONS", "PYTHONPATH")
          or key.startswith(("CARGO_", "RUST", "BEND_", "LEAN_", "UV_", "NPM_CONFIG_"))
        },
        sort_keys=True,
      ).encode()
    ).hexdigest(),
  }


def full_gate_reusable(inputs: dict | None) -> bool:
  if inputs is None:
    return False
  try:
    return json.loads(GATE_RECORD.read_text(encoding="utf-8")) == {
      **inputs,
      "result": "passed",
    }
  except (OSError, ValueError):
    return False


def save_full_gate(inputs: dict | None) -> None:
  if inputs is None:
    return
  with tempfile.NamedTemporaryFile(
    mode="w", encoding="utf-8", dir=STATE, delete=False
  ) as file:
    try:
      json.dump({**inputs, "result": "passed"}, file, sort_keys=True)
      file.flush()
      os.fsync(file.fileno())
      os.replace(file.name, GATE_RECORD)
    finally:
      if os.path.exists(file.name):
        os.unlink(file.name)


def refresh_catalog(worktree: str) -> bool:
  """Create a release candidate only when the shipped catalog changes."""
  for args in (
    ["tools/release/models_dev.py", "refresh", "--published"],
    ["tools/ci/generate-catalog-fixture.py"],
  ):
    subprocess.run(
      [sys.executable, *args],
      cwd=worktree,
      check=True,
    )
  fixture = "src/integrations/models/tests/fixtures/catalog.v1.json"
  if not git("-C", worktree, "diff", "--name-only", "--", fixture):
    return False
  subprocess.run(
    [sys.executable, "tools/release/bundle_catalog.py", "generate"],
    cwd=worktree,
    check=True,
  )
  git(
    "-C",
    worktree,
    "commit",
    "-m",
    "models: refresh bundled catalog",
    "--",
    "src/integrations/models/catalog/models-dev.json",
    "src/integrations/models/catalog/models-dev.pin.json",
    fixture,
  )
  return True


class DeliveryError(Exception):
  pass


def submit_delivery(**request) -> None:
  address = os.environ.get("EUKHE_DELIVERY_SOCKET")
  if not address:
    raise DeliveryError("EUKHE_DELIVERY_SOCKET is required for delivery")
  accepted = b"accepted\n"
  try:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
      client.connect(address)
      if hasattr(socket, "SO_PEERCRED"):
        credentials = struct.Struct("iII")
        _, owner, _ = credentials.unpack(
          client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, credentials.size)
        )
      else:
        owner = Path(address).stat().st_uid
      if owner == os.geteuid():
        raise DeliveryError("the worker cannot acknowledge its own delivery")
      client.sendall(json.dumps(request).encode())
      client.shutdown(socket.SHUT_WR)
      with client.makefile("rb") as response:
        if response.read(len(accepted) + 1) != accepted:
          raise DeliveryError("delivery was not acknowledged")
  except OSError:
    raise DeliveryError("delivery authority unavailable") from None


def origin_destinations(worktree: str) -> list[str]:
  urls = git("-C", worktree, "remote", "get-url", "--push", "--all", "origin")
  return urls.splitlines()


def push_main(worktree: str = ROOT, sha: str = "refs/heads/main") -> int:
  submit_delivery(
    action="push",
    commit=git("-C", worktree, "rev-parse", "--verify", f"{sha}^{{commit}}"),
    destinations=origin_destinations(worktree),
  )
  return 0


def dispatch(worktree: str, sha: str, refreshed: bool, archive: Path) -> None:
  github = git("-C", worktree, "remote", "get-url", "--push", "github")
  match = re.fullmatch(
    r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
    r"([\w.-]+/[\w.-]+?)(?:\.git)?",
    github,
    re.ASCII,
  )
  if not match:
    raise DeliveryError("invalid GitHub delivery destination")
  destinations = origin_destinations(worktree) if refreshed else []
  if refreshed and github not in destinations:
    destinations.append(github)
  with archive.open("rb") as stream:
    digest = hashlib.file_digest(stream, "sha256").hexdigest()
  submit_delivery(
    action="release",
    commit=sha,
    destinations=destinations,
    repository=match[1],
    sha256=digest,
  )


def run() -> int:
  STATE.mkdir(parents=True, exist_ok=True)
  common = os.path.normpath(os.path.join(ROOT, git("rev-parse", "--git-common-dir")))
  worktree = f"{os.path.dirname(common)}-ci"
  lock = os.open(
    f"{common}/eukhe-ci-nightly.lock", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o666
  )
  try:
    fcntl.flock(lock, fcntl.LOCK_EX if RELEASE else fcntl.LOCK_EX | fcntl.LOCK_NB)
  except BlockingIOError:
    print("another gate is in progress")
    return 0
  git("fetch", "--quiet", "--tags", "origin")
  sha = git("rev-parse", "origin/main")
  if not RELEASE:
    if git("log", "-1", "--format=%s", sha).startswith("nix: release.json for "):
      sha = git("rev-parse", f"{sha}^")
    for log in (STATE / "nightly.log", SUMMARY):
      if not log.is_file():
        continue
      records = log.read_text(encoding="utf-8").splitlines()
      last = next((line for line in reversed(records) if RECORD.match(line)), "")
      if last.split()[1:2] == [sha] and (log == SUMMARY or " passed in " in last):
        print(last)
        return int(" FAILED " in last)
  if os.path.exists(f"{worktree}/.git"):
    git("-C", worktree, "checkout", "--quiet", "--detach", "--force", sha)
    git(
      "-C",
      worktree,
      "clean",
      "--quiet",
      "-fdx",
      "-e",
      "/target/",
      "-e",
      "node_modules/",
    )
  else:
    git("worktree", "prune")
    git("worktree", "add", "--quiet", "--detach", "--force", worktree, sha)
  refreshed = False
  if RELEASE:
    pins = ("rust-toolchain.toml", "MODULE.bazel.lock", "flake.lock")
    try:
      subprocess.run(
        [sys.executable, "tools/release/rust_toolchain.py"], cwd=worktree, check=True
      )
      changed = git("-C", worktree, "diff", "--name-only", "HEAD", "--", *pins)
      if changed:
        git(
          "-C",
          worktree,
          "commit",
          "-m",
          "rust: refresh stable toolchain",
          "--",
          *changed.splitlines(),
        )
    except subprocess.CalledProcessError as error:
      git("-C", worktree, "checkout", "--quiet", "--detach", "--force", sha)
      stamp = datetime.now(timezone.utc).isoformat()
      tee([f"{stamp} {sha} FAILED: Rust refresh: {error}"])
      return 1
    try:
      catalog = refresh_catalog(worktree)
    except subprocess.CalledProcessError as error:
      tee(
        [
          f"{datetime.now(timezone.utc).isoformat()} catalog refresh failed: {error}; keeping pin"
        ]
      )
      catalog = False
    refreshed = bool(changed) or catalog
    if refreshed:
      sha = git("-C", worktree, "rev-parse", "HEAD")
    elif git("log", "-1", "--format=%s", sha).startswith("nix: release.json for "):
      sha = git("rev-parse", f"{sha}^")
    if not catalog:
      git("-C", worktree, "checkout", "--quiet", "--detach", "--force", sha)
  stamp = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
  release_start = time.monotonic()
  released = git("tag", "--points-at", sha, "--list", "eukhe-v*")
  if released:
    tee(
      [f"{stamp} {sha} skipped: already released as {released.replace(chr(10), ', ')}"]
    )
    return 0
  if (
    RELEASE
    and subprocess.run(
      [sys.executable, "tools/release/macos_preflight.py"],
      cwd=worktree,
      stdin=subprocess.DEVNULL,
    ).returncode
  ):
    tee([f"{stamp} {sha} FAILED: macOS preflight: no release"])
    return 1
  previous = subprocess.run(
    ["git", "describe", "--tags", "--abbrev=0", "--match", "eukhe-v*", sha],
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    text=True,
  ).stdout.rstrip("\n")
  target = Path(worktree) / "target"
  if target.is_dir():
    kib = int(subprocess.check_output(["du", "-sk", target], text=True).split()[0])
    if kib > 120 * 1024**2 or shutil.disk_usage(target).free < 200 * 1024**3:
      subprocess.run(["cargo", "clean", "--profile", "dev"], cwd=worktree, check=True)
  start = time.monotonic()
  secrets_range = f"{previous}..{sha}" if previous else sha
  env = dict(os.environ, CI_LOCAL_SECRETS_RANGE=secrets_range)
  inputs = gate_inputs(worktree, sha, env)
  reused = RELEASE and full_gate_reusable(inputs)
  if not reused:
    GATE_RECORD.unlink(missing_ok=True)
  with tempfile.TemporaryDirectory(dir=STATE) as scratch:
    archive = Path(scratch) / "linux-x64.tar"
    builder = None
    if RELEASE:
      builder = subprocess.Popen(
        [
          sys.executable,
          "tools/release/local_linux.py",
          "--sha",
          sha,
          "--output",
          str(archive),
        ],
        cwd=worktree,
        stdin=subprocess.DEVNULL,
      )
    try:
      if reused:
        LAST.write_text(f"{stamp} {sha} full gate reused from successful record\n")
        code = 0
        flaky = []
      else:
        with LAST.open("w") as last:
          code = subprocess.run(
            [
              "nice",
              "-n",
              "10",
              "make",
              "--no-print-directory",
              "-C",
              worktree,
              "ci-local",
            ],
            stdin=subprocess.DEVNULL,
            stdout=last,
            stderr=subprocess.STDOUT,
            env=env,
          ).returncode
        flaky = sorted_unique(matching(FLAKY))
      minutes = int(time.monotonic() - start) // 60
      if code:
        failed = [re.sub(r"^ *", "  ", line, count=1) for line in matching(FAILED)]
        suffix = ": no release" if RELEASE else ""
        tee(
          [
            f"{stamp} {sha} FAILED after {minutes} min{suffix} (full output: {LAST})",
            *sorted_unique(failed),
          ]
        )
        return 1
      if not reused:
        save_full_gate(inputs)
      if builder is None:
        tee([f"{stamp} {sha} passed in {minutes} min", *flaky])
        return 0
      wait_start = time.monotonic()
      if builder.wait() != 0:
        tee([f"{stamp} {sha} FAILED: Linux x64 packaging"])
        return 1
      handoff_start = time.monotonic()
    finally:
      if builder is not None and builder.poll() is None:
        builder.terminate()
        builder.wait()
    archive = archive.replace(STATE / archive.name)
    try:
      dispatch(worktree, sha, refreshed, archive)
    except (DeliveryError, subprocess.CalledProcessError):
      tee([f"{stamp} {sha} FAILED: release handoff"])
      raise
  finished = time.monotonic()
  minutes, seconds = divmod(int(finished - release_start), 60)
  gate = "full gate reused" if reused else "full gate"
  tee(
    [
      f"{stamp} {sha} passed in {minutes} min {seconds} s: release started"
      f" (preflight and setup {start - release_start:.1f} s,"
      f" {gate} {wait_start - start:.1f} s,"
      f" packaging wait after gate {handoff_start - wait_start:.1f} s,"
      f" handoff {finished - handoff_start:.1f} s)",
      *flaky,
    ]
  )
  return 0


def main() -> int:
  if len(sys.argv) < 2 or not sys.argv[1]:
    print(USAGE, file=sys.stderr)
    return 1
  os.chdir(ROOT)
  modes = {
    "push-main": push_main,
    "release": run,
    "run": run,
    "check": run,
    "status": status,
    "check-status": status,
  }
  if sys.argv[1] not in modes:
    print(USAGE, file=sys.stderr)
    return 2
  sys.stdout.reconfigure(line_buffering=True)
  try:
    return modes[sys.argv[1]]()
  except DeliveryError as error:
    print(error, file=sys.stderr)
    return 1
  except subprocess.CalledProcessError as failed:
    return failed.returncode


if __name__ == "__main__":
  raise SystemExit(main())
