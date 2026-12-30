#!/usr/bin/env python3
"""Map a staged change's files to the crates that the pre-commit clippy checks.

tools/ci/ci_local.py `clippy_touched` (the pre-commit gate, `make ci-fast`)
runs clippy on the selection: the touched crates and their reverse
dependencies. The mapping is fail-safe by construction: a selection that
cannot be made is the FULL selection (the workspace). A wrong guess can
only cost time, never coverage.

The input is one TSV row per file: `<path>` TAB `<old path>` (the old path
of a rename or copy; empty for ordinary rows). ci_local.py makes the rows
from `git diff --cached --name-status -M`.

The output is `crates` (a comma list, empty for the full selection) and
`scope` (the human-readable decision), written to the file in
`GITHUB_OUTPUT` (a plain report otherwise), plus a per-path report on stdout.

Usage:

    GITHUB_OUTPUT="${out}" python3 tools/ci/ci_pr_crates.py <<<"${rows}"

tools/ci/ci_local.py imports `select_crates` and `write_outputs`.

Tests: python3 tools/ci/test_ci_pr_crates.py
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from check_crate_layers import (
  AREAS,
  OWNERS,
  graph_of,
  ownership_mismatches,
  workspace_metadata,
)

PACKAGES = {path: name for name, path in OWNERS.items()}

ROOT = Path(__file__).resolve().parents[2]
TEST_INPUTS = {
  "src/apps/cli/tests/support/durable_store.rs": "eukhe-daemon",
  "src/apps/dashboard/ui/src/tokens.stylex.ts": "eukhe-bend",
  "src/integrations/models/catalog/models-dev.json": "eukhe-ai",
  "src/integrations/models/tests/fixtures/catalog.v1.json": "eukhe-ai",
  "verification/laws/dash_policy.bend": "eukhe-dashboard",
}


def read_rows(path: Path) -> list[tuple[str, str]]:
  """The change rows, read raw: a leading-space path (` crates/...`)
  must stay the non-crate path it is, never be stripped into a crate
  mapping. The fields are tab-separated, so no strip is needed or safe."""
  rows: list[tuple[str, str]] = []
  for line in path.read_text(encoding="utf-8").splitlines():
    if not line.strip():
      continue
    name, _, previous = line.partition("\t")
    rows.append((name, previous))
  return rows


def select_crates(rows: list[tuple[str, str]]) -> list[str] | None:
  """The touched crates and reverse dependencies, or None for the full
  selection.

  Only known workspace package paths narrow. Everything else (the workflow,
  CI tooling, the runtime sidecar, workspace-level Cargo files, install
  scripts, docs) affects more than any crate subset, and a rename
  counts both sides. An undecidable list (empty rows, an empty path or an
  unknown crate) fails safe to the full selection.
  """
  if not rows:
    return None
  try:
    metadata = workspace_metadata(ROOT)
    if ownership_mismatches(metadata, ROOT):
      print("workspace ownership changed: the full selection runs")
      return None
  except (OSError, subprocess.CalledProcessError, ValueError) as error:
    print(f"cannot read workspace: {error}; the full selection runs")
    return None
  graph = graph_of(metadata)
  crates: set[str] = set()
  for name, previous in rows:
    if not name:
      print("an empty filename in the change list: the full selection runs")
      return None
    for candidate in (name, previous):
      if not candidate:
        continue
      consumer = TEST_INPUTS.get(candidate)
      if consumer:
        if consumer not in graph:
          return None
        crates.add(consumer)
      if consumer and not candidate.startswith("src/"):
        continue
      parts = candidate.split("/")
      if any(part in ("", ".", "..") for part in parts):
        return None
      if parts[0] not in AREAS or len(parts) < 3:
        print(f"non-crate path {candidate}: the full selection runs")
        return None
      package = PACKAGES.get("/".join(parts[:3]))
      if not package:
        package = PACKAGES.get("/".join(parts[:2]))
        if (
          package == "eukhe-core"
          and len(parts) > 3
          and parts[2] not in ("assets", "examples", "src", "tests")
        ):
          package = None
      if package == "eukhe-sdk" and (
        len(parts) < 4
        or parts[3] not in ("Cargo.toml", "BUILD.bazel", "src", "tests", "examples")
      ):
        return None
      if not package:
        print(f"unknown crate {parts[2]}: the full selection runs")
        return None
      crates.add(package)
  if "eukhe-types" in crates:
    return sorted(graph)
  while True:
    dependents = {
      crate for crate, deps in graph.items() if any(dep in crates for dep, _ in deps)
    }
    expanded = crates | dependents
    if expanded == crates:
      return sorted(crates)
    crates = expanded


def write_outputs(crates: list[str] | None, output_path: str) -> None:
  lines = []
  if crates is None:
    lines.append("crates=")
    lines.append("scope=all")
  else:
    lines.append("crates=" + ",".join(crates))
    lines.append(f"scope=crates ({len(crates)}: {', '.join(crates)})")
  if output_path and output_path != "/dev/null":
    with open(output_path, "a", encoding="utf-8") as handle:
      handle.write("\n".join(lines) + "\n")
  print("selection: " + lines[1].removeprefix("scope="))
  if crates:
    print("crates selected: " + ",".join(crates))


def main() -> int:
  rows = read_rows(Path(sys.argv[1]) if len(sys.argv) > 1 else Path("/dev/stdin"))
  crates = select_crates(rows)
  write_outputs(crates, os.environ.get("GITHUB_OUTPUT", "/dev/null"))
  return 0


if __name__ == "__main__":
  raise SystemExit(main())
