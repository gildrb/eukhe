#!/usr/bin/env python3
"""The notes of an eukhe release: what changed since the previous release.

Usage: release_notes.py --version X.Y.P --sha <commit> [--previous <tag>] < subjects

Reads the first-parent commit subjects since the previous release on
stdin, newest first, one per line (`git log --first-parent --format=%s
<previous>..<sha>`), and prints the release body as Markdown.

The rule, deterministic from the subjects alone (no model call):
- A subject `area: change` belongs to its area, in lower case. The area
  is one or more short lowercase labels separated by `, `, each made of
  letters, digits, `-`, `_`, `/` or `.`. A subject that does not begin
  with such an area and `: ` (a merge, a prose subject, a prefixless
  change) is left out.
- Internal areas are left out: any subject whose area contains an
  internal label is omitted. `.github/scripts/release/COMMIT_STYLE.md`
  is the rule a subject is written by; the notes are only its
  consequence.
- Areas are listed in the order of their newest change; inside an area
  the changes keep the log order (newest first). Each change is the
  subject's text after the area, unchanged.
- A release with no user-facing change says so.
"""

from __future__ import annotations

import argparse
import re
import sys

INTERNAL_AREAS = frozenset(
    {
        "agents",
        "autoresearch",
        "chore",
        "ci",
        "ci-fast",
        "ci-local",
        "clippy",
        "comments",
        "deny",
        "deps",
        "docs",
        "e2e",
        "laws",
        "license",
        "make",
        "media",
        "nix",
        "readme",
        "refactor",
        "release",
        "runtime",
        "site",
        "style",
        "test",
        "tests",
        "workspace_snapshot",
    }
)
AREA_LABEL = re.compile(r"^[a-z0-9][a-z0-9/_.-]*$")


def split_subject(subject: str) -> tuple[str, str] | None:
    """The (area, change) of one subject, or None when it has no area."""
    area, separator, change = subject.partition(": ")
    area = area.strip().lower()
    change = change.strip()
    if not separator or not change:
        return None
    labels = area.split(", ")
    if not all(AREA_LABEL.fullmatch(label) for label in labels):
        return None
    return area, change


def group(subjects: list[str]) -> list[tuple[str, list[str]]]:
    """The user-facing changes grouped by area, areas in order of their
    newest change."""
    groups: dict[str, list[str]] = {}
    for subject in subjects:
        if not subject.strip():
            continue
        parsed = split_subject(subject)
        if parsed is None:
            continue
        area, change = parsed
        if any(label in INTERNAL_AREAS for label in area.split(", ")):
            continue
        groups.setdefault(area, []).append(change)
    return list(groups.items())


def render(version: str, sha: str, previous: str | None, subjects: list[str]) -> str:
    lines = [f"eukhe {version}, built from {sha}; the full gate passed on it.", ""]
    since = f" since {previous}" if previous else ""
    groups = group(subjects)
    if not groups:
        lines.append(f"No user-facing change{since}.")
    else:
        lines.append(f"## Changes{since}")
        lines.append("")
        for area, changes in groups:
            if len(changes) == 1:
                lines.append(f"- **{area}**: {changes[0]}")
            else:
                lines.append(f"- **{area}**:")
                lines.extend(f"  - {change}" for change in changes)
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--version", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--previous", default=None)
    args = parser.parse_args()
    subjects = sys.stdin.read().splitlines()
    sys.stdout.write(render(args.version, args.sha, args.previous, subjects))
    return 0


if __name__ == "__main__":
    sys.exit(main())
