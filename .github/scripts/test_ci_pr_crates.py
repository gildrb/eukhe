#!/usr/bin/env python3
"""Test battery for the change-to-crates mapping (.github/scripts/ci_pr_crates.py,
the selection of the pre-commit clippy in .github/scripts/ci_local.py).

The contracts, pinned on the row shape (`<path>` TAB `<old path>`):
  - a crate-only change maps to those crates and their transitive dependents;
  - ANY non-crate path - and a rename's removed side too - fails safe to
    the full selection;
  - an undecidable list (empty input, an empty path row) fails safe to the
    full selection, never to an empty selection: a narrowed run that checks
    nothing would masquerade as green.

Run: python3 .github/scripts/test_ci_pr_crates.py
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import ci_local

SCRIPTS_DIR = Path(__file__).resolve().parent
MAPPER = SCRIPTS_DIR / "ci_pr_crates.py"


def run_mapper(rows: list[str]) -> tuple[int, str, dict[str, str]]:
  output = Path(tempfile.mkdtemp()) / "github-output"
  env = dict(os.environ)
  env["GITHUB_OUTPUT"] = str(output)
  listing = Path(tempfile.mkdtemp()) / "changes.tsv"
  listing.write_text("\n".join(rows) + "\n", encoding="utf-8")
  result = subprocess.run(
    [sys.executable, str(MAPPER), str(listing)],
    capture_output=True,
    text=True,
    env=env,
    check=False,
  )
  outputs = {}
  for line in output.read_text().splitlines():
    key, _, value = line.partition("=")
    outputs[key] = value
  return result.returncode, result.stdout, outputs


class TheMappingTestCase(unittest.TestCase):
  def test_a_crate_only_change_narrows_to_those_crates(self):
    rc, out, outputs = run_mapper(
      [
        "runtime/daemon/src/main.rs",
        "runtime/daemon/src/roster.rs",
        "apps/tui/src/view/runs.rs",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(
      outputs["crates"], "eukhe-cli,eukhe-daemon,eukhe-gateway,eukhe-tui"
    )
    self.assertIn(
      "crates (4: eukhe-cli, eukhe-daemon, eukhe-gateway, eukhe-tui)", outputs["scope"]
    )

  def test_any_non_crate_path_fails_safe_to_the_full_selection(self):
    rc, out, outputs = run_mapper(
      [
        "engine/agent/src/lib.rs",
        ".github/workflows/eukhe-release.yml",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertEqual(outputs["scope"], "all")
    self.assertIn("non-crate path .github/workflows/eukhe-release.yml", out)

  def test_a_renames_removed_side_counts_too(self):
    rc, out, outputs = run_mapper(
      [
        "apps/cli/src/new.rs\tdocs/old-location.md",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertIn("non-crate path docs/old-location.md", out)

  def test_a_rename_within_crates_narrows_to_both_crates(self):
    rc, out, outputs = run_mapper(
      [
        "apps/tui/src/editor/selection.rs\tapps/tui/src/selection.rs",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "eukhe-cli,eukhe-gateway,eukhe-tui")

  def test_types_only_runs_every_crate(self):
    rc, out, outputs = run_mapper(["protocol/types/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    metadata = subprocess.check_output(
      ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
      cwd=SCRIPTS_DIR.parents[1],
    )
    packages = sorted(p["name"] for p in json.loads(metadata)["packages"])
    self.assertEqual(outputs["crates"], ",".join(packages))

  def test_platform_reaches_host_consumers_without_rebuilding_wire_types(self):
    rc, out, outputs = run_mapper(["runtime/platform/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    crates = outputs["crates"].split(",")
    for consumer in ("eukhe-platform", "eukhe-client", "eukhe-bend", "eukhe-daemon"):
      self.assertIn(consumer, crates)
    self.assertNotIn("eukhe-types", crates)

  def test_a_rename_from_an_old_area_never_narrows(self):
    rc, out, outputs = run_mapper(["protocol/theme/src/lib.rs\tapps/theme/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["scope"], "all")

  def test_desktop_changes_reach_session_hosts(self):
    rc, out, outputs = run_mapper(["integrations/desktop/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(
      outputs["crates"], "eukhe-cli,eukhe-core,eukhe-daemon,eukhe-desktop,eukhe-sdk"
    )

  def test_budget_changes_reach_core_without_selecting_wire_clients(self):
    rc, out, outputs = run_mapper(["engine/budget/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(
      outputs["crates"], "eukhe-budget,eukhe-cli,eukhe-core,eukhe-daemon,eukhe-sdk"
    )

  def test_files_read_across_crates_include_their_consumers_even_after_rename(self):
    for path, consumer in (
      ("integrations/models/catalog/models-dev.json", "eukhe-ai"),
      ("integrations/models/tests/fixtures/catalog.v1.json", "eukhe-ai"),
      ("apps/cli/tests/support/durable_store.rs", "eukhe-daemon"),
      ("apps/dashboard/ui/src/tokens.stylex.ts", "eukhe-bend"),
      ("laws/dash_policy.bend", "eukhe-dashboard"),
    ):
      with self.subTest(path=path):
        rc, out, outputs = run_mapper([f"protocol/sdk/tests/new.rs\t{path}"])
        self.assertEqual(rc, 0, out)
        self.assertIn(consumer, outputs["crates"].split(","))

  def test_non_cargo_sdk_schema_keeps_full_coverage(self):
    rc, out, outputs = run_mapper(["crates/eukhe-sdk/acp.schema.json"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["scope"], "all")

  def test_dashboard_inputs_reach_local_gates(self):
    self.assertIn(
      "eukhe-dashboard", ci_local.select_crates([("laws/dash_policy.bend", "")])
    )
    with patch.object(ci_local, "dashboard_ui") as check:
      ci_local.dashboard_ui_changed(
        [("", "engine/agent/assets/export-html/fixtures.ts")]
      )
      check.assert_called_once_with()

  def test_pre_push_covers_cross_workspace_provider_calls(self):
    for path, old, extra in (
      ("apps/tui/src/view.rs", "", True),
      ("apps/tui/view.txt", "apps/tui/src/nested/view.rs", True),
      ("apps/tui/tests/view.rs", "", False),
      ("engine/agent/src/lib.rs", "", False),
      ("Cargo.toml", "", False),
    ):
      with self.subTest(path=path), patch.object(ci_local, "run") as run:
        ci_local.tests_touched([(path, old)])
        self.assertEqual(run.call_count, 2 if extra else 1)
        if extra:
          args = run.call_args.args
          self.assertIn("eukhe-core", args)
          self.assertIn("every_provider_request_path_passes_a_budget_gate", args)
          self.assertIn("--no-tests=fail", args)

  def test_right_crate_name_under_wrong_owner_does_not_narrow(self):
    rc, out, outputs = run_mapper(["protocol/daemon/src/main.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["scope"], "all")

  def test_tui_only_runs_cli_and_gateway_too(self):
    rc, out, outputs = run_mapper(["apps/tui/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "eukhe-cli,eukhe-gateway,eukhe-tui")

  def test_client_only_runs_every_client_dependent(self):
    rc, out, outputs = run_mapper(["protocol/client/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(
      outputs["crates"],
      "eukhe-cli,eukhe-client,eukhe-dashboard,eukhe-gateway,eukhe-tui",
    )

  def test_dashboard_only_runs_cli_too(self):
    rc, out, outputs = run_mapper(["apps/dashboard/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "eukhe-cli,eukhe-dashboard")

  def test_an_unknown_crate_fails_safe(self):
    rc, out, outputs = run_mapper(["crates/eukhe-future/src/lib.rs"])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertIn("unknown crate eukhe-future", out)

  def test_an_empty_filename_row_fails_safe(self):
    rc, out, outputs = run_mapper(
      [
        "\tengine/core/src/lib.rs",
        "runtime/daemon/src/lib.rs",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertEqual(outputs["scope"], "all")
    self.assertIn("empty filename", out)

  def test_an_empty_list_fails_safe_to_the_full_selection(self):
    rc, out, outputs = run_mapper([])
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertEqual(outputs["scope"], "all")

  def test_a_whitespace_prefixed_path_is_a_non_crate_path(self):
    rc, out, outputs = run_mapper(
      [
        " engine/agent/src/lib.rs",
        "apps/tui/src/lib.rs",
      ]
    )
    self.assertEqual(rc, 0, out)
    self.assertEqual(outputs["crates"], "")
    self.assertIn("non-crate path  engine/agent/src/lib.rs", out)


if __name__ == "__main__":
  unittest.main(verbosity=2)
