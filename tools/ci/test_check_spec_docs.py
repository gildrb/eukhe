#!/usr/bin/env python3
"""Tests for check_spec_docs.py: stale or unaccounted pillar specs fail.

Run: python3 tools/ci/test_check_spec_docs.py
"""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from check_spec_docs import gaps_of  # noqa: E402  (the tool under test)

SPEC = """# pillar
Status: spec-only. Last reconciled against the current tree on 2027-01-02.
## 2. Requirements
|Id|Requirement|
|---|---|
|{id}|Do the thing.|
## 3. What exists in eukhe
### Current tree
`src/lib.rs:1`
## 10. Current coverage
|Id|State|Evidence|
|---|---|---|
|{id}|planned|—|
"""


class SpecDocsTestCase(unittest.TestCase):
  def tree(self, specs: dict[str, str] | None = None) -> Path:
    root = Path(tempfile.mkdtemp())
    (root / "src").mkdir()
    (root / "src/lib.rs").write_text("pub fn x() {}\n")
    (root / "verification/spec").mkdir(parents=True)
    (root / "verification/spec/README.md").write_text(
      "# spec\n## Current state and priorities\n"
    )
    (root / "verification/spec/PILLARS.md").write_text(
      "# pillars\n## Planned-pillar designs\n"
    )
    base = {
      "security": SPEC.format(id="C1"),
      "record": SPEC.format(id="R1"),
      "orchestration": SPEC.format(id="Q1"),
      "contract": SPEC.format(id="W1"),
    }
    for pillar, text in {**base, **(specs or {})}.items():
      path = root / "verification/spec" / pillar / "SPEC.md"
      path.parent.mkdir(parents=True, exist_ok=True)
      path.write_text(text)
    return root

  def test_current_specs_pass(self) -> None:
    self.assertEqual(gaps_of(self.tree()), [])

  def test_overview_stale_path_fails(self) -> None:
    root = self.tree()
    (root / "verification/spec/README.md").write_text(
      "# spec\n## Current state and priorities\n`crates/eukhe-core`\n"
    )
    gaps = gaps_of(root)
    self.assertTrue(
      any("README.md: stale old layout reference" in gap for gap in gaps), gaps
    )

  def test_missing_status_fails(self) -> None:
    text = SPEC.format(id="C1").replace(
      "Status: spec-only. Last reconciled against the current tree on 2027-01-02.\n", ""
    )
    gaps = gaps_of(self.tree({"security": text}))
    self.assertTrue(any("needs a Status line" in gap for gap in gaps), gaps)

  def test_missing_requirement_coverage_fails(self) -> None:
    text = SPEC.format(id="C1").replace("|C1|planned|—|", "")
    gaps = gaps_of(self.tree({"security": text}))
    self.assertIn(
      "verification/spec/security/SPEC.md: requirement C1 is missing from section 10",
      gaps,
    )

  def test_unknown_coverage_state_fails(self) -> None:
    text = SPEC.format(id="C1").replace("|C1|planned|—|", "|C1|done|—|")
    gaps = gaps_of(self.tree({"security": text}))
    self.assertTrue(any("unknown state" in gap for gap in gaps), gaps)

  def test_stale_old_layout_fails(self) -> None:
    text = SPEC.format(id="C1").replace("src/lib.rs:1", "crates/eukhe/src/lib.rs")
    gaps = gaps_of(self.tree({"security": text}))
    self.assertTrue(any("stale old layout reference" in gap for gap in gaps), gaps)

  def test_missing_current_path_fails(self) -> None:
    text = SPEC.format(id="C1").replace("src/lib.rs:1", "src/missing.rs")
    gaps = gaps_of(self.tree({"security": text}))
    self.assertIn(
      "verification/spec/security/SPEC.md: section 3 cites missing path src/missing.rs",
      gaps,
    )

  def test_partial_coverage_requires_evidence_path(self) -> None:
    text = SPEC.format(id="C1").replace("|C1|planned|—|", "|C1|partial|none|")
    gaps = gaps_of(self.tree({"security": text}))
    self.assertTrue(any("cites no existing path" in gap for gap in gaps), gaps)

  def test_duplicate_coverage_fails(self) -> None:
    text = SPEC.format(id="C1").replace(
      "|C1|planned|—|", "|C1|planned|—|\n|C1|planned|—|"
    )
    gaps = gaps_of(self.tree({"security": text}))
    self.assertTrue(any("more than once" in gap for gap in gaps), gaps)


if __name__ == "__main__":
  unittest.main()
