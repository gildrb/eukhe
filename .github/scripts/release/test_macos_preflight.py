#!/usr/bin/env python3
"""Focused release preflight command and failure tests."""

from __future__ import annotations

import os
import subprocess
import sys
import tomllib
import unittest
from pathlib import Path
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import macos_preflight  # noqa: E402

PIN = tomllib.loads(
  (Path(__file__).resolve().parents[3] / "rust-toolchain.toml").read_text()
)["toolchain"]["channel"]
TARGET = "aarch64-apple-darwin"


class MacosPreflightTestCase(unittest.TestCase):
  @patch("macos_preflight.subprocess.run")
  def test_target_setup_precedes_locked_desktop_check(self, run):
    with patch.dict(
      os.environ, {"RUSTUP_TOOLCHAIN": "nightly", "RUSTC": "/other/rustc"}
    ):
      self.assertEqual(macos_preflight.main(), 0)

    expected_env = run.call_args_list[0].kwargs["env"]
    self.assertNotIn("RUSTUP_TOOLCHAIN", expected_env)
    self.assertNotIn("RUSTC", expected_env)
    self.assertEqual(
      run.call_args_list,
      [
        call(
          ["rustup", "target", "add", "--toolchain", PIN, TARGET],
          env=expected_env,
          check=True,
        ),
        call(
          [
            "cargo",
            f"+{PIN}",
            "check",
            "--locked",
            "-p",
            "eukhe-desktop",
            "--target",
            TARGET,
          ],
          env=expected_env,
          check=True,
        ),
      ],
    )

  @patch("macos_preflight.subprocess.run")
  def test_missing_target_stops_before_cargo(self, run):
    run.side_effect = subprocess.CalledProcessError(1, "rustup")
    self.assertEqual(macos_preflight.main(), 1)
    self.assertEqual(run.call_count, 1)

  @patch("macos_preflight.subprocess.run")
  def test_check_failure_rejects_release(self, run):
    run.side_effect = [None, subprocess.CalledProcessError(1, "cargo")]
    self.assertEqual(macos_preflight.main(), 1)
    self.assertEqual(run.call_count, 2)

  @patch("macos_preflight.subprocess.run")
  def test_unavailable_rustup_rejects_release(self, run):
    run.side_effect = FileNotFoundError("rustup")
    self.assertEqual(macos_preflight.main(), 1)
    self.assertEqual(run.call_count, 1)


if __name__ == "__main__":
  unittest.main(verbosity=2)
