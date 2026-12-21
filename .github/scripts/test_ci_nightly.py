#!/usr/bin/env python3
"""Regression tests for the exact-candidate full-gate release receipt."""

from __future__ import annotations

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

SCRIPT = Path(__file__).with_name("ci_nightly.py")
spec = importlib.util.spec_from_file_location("ci_nightly", SCRIPT)
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)


class FullGateReceiptTests(unittest.TestCase):
  def test_receipt_requires_exact_inputs_and_successful_write(self):
    with tempfile.TemporaryDirectory() as scratch:
      state = Path(scratch)
      inputs = {
        "sha": "candidate",
        "secrets_range": "previous..candidate",
        "machine": "machine-one",
        "sources": {"mise.toml": "pin-one"},
      }
      with (
        mock.patch.object(ci, "STATE", state),
        mock.patch.object(ci, "GATE_RECORD", state / "full-gate.json"),
      ):
        self.assertFalse(ci.full_gate_reusable(inputs))
        ci.save_full_gate(inputs)
        self.assertTrue(ci.full_gate_reusable(inputs))
        for changed in (
          {**inputs, "sha": "refreshed-candidate"},
          {**inputs, "machine": "machine-two"},
          {**inputs, "secrets_range": "different-range"},
          {**inputs, "sources": {"mise.toml": "pin-two"}},
        ):
          self.assertFalse(ci.full_gate_reusable(changed))
        (state / "full-gate.json").write_text(
          json.dumps({**inputs, "result": "FAILED"})
        )
        self.assertFalse(ci.full_gate_reusable(inputs))
        (state / "full-gate.json").write_text("{" + "invalid")
        self.assertFalse(ci.full_gate_reusable(inputs))

  def test_dirty_and_changed_gate_inputs_cannot_reuse(self):
    with tempfile.TemporaryDirectory() as scratch:
      root = Path(scratch)
      for path in ("mise.toml", "rust-toolchain.toml", ".github/scripts/toolchain.env"):
        file = root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("pin-one")
      with mock.patch.object(ci, "git", return_value=""):
        original = ci.gate_inputs(scratch, "candidate", {"PATH": "/tools"})
        self.assertIsNotNone(original)
        self.assertEqual(
          original, ci.gate_inputs(scratch, "candidate", {"PATH": "/new-tools"})
        )
        self.assertNotEqual(
          original,
          ci.gate_inputs(scratch, "candidate", {"RUSTFLAGS": "-Cdebug-assertions=no"}),
        )
        (root / "mise.toml").write_text("pin-two")
        self.assertNotEqual(
          original, ci.gate_inputs(scratch, "candidate", {"PATH": "/tools"})
        )
      with mock.patch.object(ci, "git", return_value=" M mise.toml"):
        self.assertIsNone(ci.gate_inputs(scratch, "candidate", {"PATH": "/tools"}))

  def release(
    self, *, candidate="candidate", receipt=None, gate_code=0, preflight_code=0
  ):
    with tempfile.TemporaryDirectory() as scratch:
      root = Path(scratch) / "repo"
      root.mkdir()
      worktree = Path(scratch) / "repo-ci"
      worktree.mkdir()
      (root / ".git").mkdir()
      (worktree / ".git").touch()
      state = Path(scratch) / "state"
      state.mkdir()
      record = state / "full-gate.json"
      if receipt is not None:
        record.write_text(json.dumps(receipt))
      calls = []
      inputs = {
        "sha": candidate,
        "machine": "machine-one",
        "sources": {"mise.toml": "pin-one"},
      }

      def git(*args):
        if args == ("rev-parse", "--git-common-dir"):
          return str(root / ".git")
        if args == ("rev-parse", "origin/main"):
          return "base"
        if args == ("-C", str(worktree), "rev-parse", "HEAD"):
          return candidate
        if args[0] == "tag":
          return ""
        if args[0] == "log":
          return "feature"
        return ""

      def run(args, **kwargs):
        if "macos_preflight.py" in " ".join(args):
          calls.append("preflight")
          return SimpleNamespace(returncode=preflight_code)
        if "ci-local" in args:
          calls.append("gate")
          return SimpleNamespace(returncode=gate_code)
        if args[:2] == ["git", "describe"]:
          return SimpleNamespace(stdout="")
        return SimpleNamespace(returncode=0)

      class Builder:
        def __init__(self, args, **kwargs):
          calls.append("package")
          Path(args[-1]).write_bytes(b"archive")

        def wait(self):
          return 0

        def poll(self):
          return 0

      def dispatch(*args):
        calls.append("dispatch")

      with (
        mock.patch.multiple(
          ci,
          ROOT=str(root),
          STATE=state,
          SUMMARY=state / "nightly.log",
          LAST=state / "nightly-last.log",
          GATE_RECORD=record,
          RELEASE=True,
          CHECK=False,
        ),
        mock.patch.object(ci, "git", side_effect=git),
        mock.patch.object(ci, "refresh_catalog", return_value=candidate != "base"),
        mock.patch.object(ci, "gate_inputs", return_value=inputs),
        mock.patch.object(ci, "dispatch", side_effect=dispatch),
        mock.patch.object(ci.shutil, "which", return_value="/bin/gh"),
        mock.patch.object(ci.subprocess, "run", side_effect=run),
        mock.patch.object(ci.subprocess, "Popen", side_effect=Builder),
      ):
        result = ci.run()
        summary = (state / "nightly.log").read_text()
        saved = json.loads(record.read_text()) if record.exists() else None
      return result, calls, summary, saved

  def test_matching_success_reuses_gate_but_packages_and_dispatches(self):
    receipt = {
      "sha": "candidate",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    result, calls, summary, saved = self.release(receipt=receipt)
    self.assertEqual(
      (result, calls, saved), (0, ["preflight", "package", "dispatch"], receipt)
    )
    self.assertIn("full gate reused", summary)

  def test_refresh_candidate_sha_must_match_receipt(self):
    stale = {
      "sha": "base",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    result, calls, summary, saved = self.release(receipt=stale)
    self.assertEqual(
      (result, calls, saved["sha"]),
      (0, ["preflight", "package", "gate", "dispatch"], "candidate"),
    )
    self.assertNotIn("full gate reused", summary)

  def test_failed_record_on_same_sha_runs_full_gate(self):
    failed = {
      "sha": "candidate",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "FAILED",
    }
    result, calls, summary, saved = self.release(receipt=failed)
    self.assertEqual(
      (result, calls, saved),
      (
        0,
        ["preflight", "package", "gate", "dispatch"],
        {**failed, "result": "passed"},
      ),
    )
    self.assertNotIn("full gate reused", summary)

  def test_failed_gate_invalidates_receipt_and_does_not_dispatch(self):
    stale = {
      "sha": "base",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    result, calls, summary, saved = self.release(receipt=stale, gate_code=1)
    self.assertEqual(
      (result, calls, saved), (1, ["preflight", "package", "gate"], None)
    )
    self.assertIn("FAILED", summary)

  def test_preflight_failure_stops_before_gate_and_package(self):
    result, calls, summary, saved = self.release(preflight_code=1)
    self.assertEqual((result, calls, saved), (1, ["preflight"], None))
    self.assertIn("FAILED: macOS preflight: no release", summary)


if __name__ == "__main__":
  unittest.main()
