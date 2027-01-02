#!/usr/bin/env python3
"""Check the four planned pillar specs are reconciled with the current tree.

Each of verification/spec/{security,record,orchestration,contract}/SPEC.md
must carry a Status line, have a `## 10. Current coverage` table accounting
for every requirement ID in its `## 2. Requirements` table, and cite only
existing repository paths in its current-tree section and coverage table.
Old branch/layout references fail.

Exit 1 with the list of gaps."""

from __future__ import annotations

import re
import sys
from pathlib import Path

PILLARS = ("security", "record", "orchestration", "contract")
OLD_LAYOUT = re.compile(
  r"origin/merge/main-into-client-sdk|0355548|(?<![A-Za-z0-9_./-])(?:crates|bend|laws|spec)/"
)
STATUS_LINE = re.compile(
  r"^Status:.*Last reconciled against the current tree on \d{4}-\d{2}-\d{2}", re.M
)
REQUIREMENT_ID = re.compile(r"^[A-Z]+[0-9]+$")
COVERAGE_STATE = {"built", "partial", "planned"}
PATH_PREFIXES = ("src/", "verification/", "tools/", "skills/", ".github/")
ROOT_FILES = {
  "Makefile",
  "Cargo.toml",
  "AGENTS.md",
  "README.md",
  "autoresearch.sh",
  ".pre-commit-config.yaml",
}


def section(text: str, heading: str) -> str | None:
  lines = text.splitlines()
  start = None
  for index, line in enumerate(lines):
    if line.startswith("## ") and heading.lower() in line.lower():
      start = index + 1
      break
  if start is None:
    return None
  end = next(
    (i for i in range(start, len(lines)) if lines[i].startswith("## ")), len(lines)
  )
  return "\n".join(lines[start:end])


def table_ids(text: str) -> list[str]:
  ids = []
  for line in text.splitlines():
    if not line.startswith("|"):
      continue
    cols = [col.strip() for col in line.strip("|").split("|")]
    if cols and REQUIREMENT_ID.fullmatch(cols[0]):
      ids.append(cols[0])
  return ids


def path_tokens(text: str) -> list[str]:
  tokens = []
  for token in re.findall(r"`([^`\n]+)`", text):
    bare = token.split(":", 1)[0].strip()
    if not bare or "*" in bare or " " in bare or "<" in bare or ">" in bare:
      continue
    if bare in ROOT_FILES or bare.startswith(PATH_PREFIXES):
      tokens.append(bare)
  return tokens


def gaps_of(root: Path) -> list[str]:
  root = root.resolve()
  gaps: list[str] = []
  for name, marker in (
    ("README.md", "## Current state and priorities"),
    ("PILLARS.md", "## Planned-pillar designs"),
  ):
    path = root / "verification" / "spec" / name
    rel = str(path.relative_to(root))
    if not path.is_file():
      gaps.append(f"{rel}: spec overview is missing")
      continue
    text = path.read_text()
    if marker not in text:
      gaps.append(f"{rel}: missing {marker!r}")
    old = OLD_LAYOUT.search(text)
    if old:
      gaps.append(f"{rel}: stale old layout reference {old.group(0)!r}")
    for cited in path_tokens(text):
      if not (root / cited).exists():
        gaps.append(f"{rel}: cites missing path {cited}")
  for pillar in PILLARS:
    path = root / "verification" / "spec" / pillar / "SPEC.md"
    rel = str(path.relative_to(root))
    if not path.is_file():
      gaps.append(f"{rel}: pillar spec is missing")
      continue
    text = path.read_text()
    if not STATUS_LINE.search(text):
      gaps.append(
        f"{rel}: needs a Status line with 'Last reconciled against the current tree on YYYY-MM-DD'"
      )
    old = OLD_LAYOUT.search(text)
    if old:
      gaps.append(f"{rel}: stale old layout reference {old.group(0)!r}")
    requirements = section(text, "2. Requirements")
    if requirements is None:
      gaps.append(f"{rel}: missing '## 2. Requirements'")
    else:
      requirement_ids = table_ids(requirements)
      if not requirement_ids:
        gaps.append(f"{rel}: no requirement IDs in section 2")
      coverage = section(text, "10. Current coverage")
      if coverage is None:
        gaps.append(f"{rel}: missing '## 10. Current coverage'")
      else:
        seen: list[str] = []
        for line in coverage.splitlines():
          if not line.startswith("|"):
            continue
          cols = [col.strip() for col in line.strip("|").split("|")]
          if not cols or not REQUIREMENT_ID.fullmatch(cols[0]):
            continue
          found = cols[0]
          seen.append(found)
          if len(cols) < 3:
            gaps.append(f"{rel}: coverage row {found} needs Id, State and Evidence")
            continue
          state = cols[1].lower()
          evidence = cols[2]
          if state not in COVERAGE_STATE:
            gaps.append(f"{rel}: coverage row {found} has unknown state {cols[1]!r}")
          if state in {"built", "partial"} and not path_tokens(evidence):
            gaps.append(
              f"{rel}: coverage row {found} is {state} but cites no existing path"
            )
          if found not in requirement_ids:
            gaps.append(f"{rel}: coverage row {found} has no requirement")
        for found in requirement_ids:
          if found not in seen:
            gaps.append(f"{rel}: requirement {found} is missing from section 10")
        duplicates = sorted({found for found in seen if seen.count(found) > 1})
        for found in duplicates:
          gaps.append(
            f"{rel}: requirement {found} appears more than once in section 10"
          )
        for cited in path_tokens(coverage):
          if not (root / cited).exists():
            gaps.append(f"{rel}: section 10 cites missing path {cited}")
    current = section(text, "3. What exists in eukhe")
    if current is None:
      gaps.append(f"{rel}: missing '## 3. What exists in eukhe'")
    else:
      for cited in path_tokens(current):
        if not (root / cited).exists():
          gaps.append(f"{rel}: section 3 cites missing path {cited}")
  return gaps


if __name__ == "__main__":
  gaps = gaps_of(Path(sys.argv[1] if len(sys.argv) > 1 else "."))
  for gap in gaps:
    print(gap)
  sys.exit(1 if gaps else 0)
