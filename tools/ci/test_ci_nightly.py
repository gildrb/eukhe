#!/usr/bin/env python3
"""Regression tests for the exact-candidate full-gate release receipt."""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import socket
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

SCRIPT = Path(__file__).with_name("ci_nightly.py")
spec = importlib.util.spec_from_file_location("ci_nightly", SCRIPT)
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)


class DispatchTests(unittest.TestCase):
  def setUp(self):
    scratch = tempfile.TemporaryDirectory()
    self.addCleanup(scratch.cleanup)
    self.root = scratch.name
    self.address = str(Path(self.root) / "authority")
    self.archive = Path(self.root) / "archive"
    self.archive.write_bytes(b"build")
    self.sha = "a" * 40
    self.github = "https://github.com/example/project.git"
    self.origins = ["primary", "mirror"]
    env = mock.patch.dict(os.environ, EUKHE_DELIVERY_SOCKET=self.address)
    env.start()
    self.addCleanup(env.stop)

    def git(*args):
      self.assertEqual(args[:2], ("-C", self.root))
      if args[2:] == ("rev-parse", "--verify", "refs/heads/main^{commit}"):
        return self.sha
      if args[2:] == ("remote", "get-url", "--push", "github"):
        return self.github
      if args[2:] == ("remote", "get-url", "--push", "--all", "origin"):
        return "\n".join(self.origins)
      self.fail("unexpected git operation")

    remote = mock.patch.object(ci, "git", side_effect=git)
    remote.start()
    self.addCleanup(remote.stop)

  def exchange(self, send, reply=b"accepted\n"):
    def serve():
      client, _ = listener.accept()
      with client:
        client.settimeout(3)
        with client.makefile("rb") as stream:
          request = json.load(stream)
        client.sendall(reply)
        return request

    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
      listener.settimeout(3)
      listener.bind(self.address)
      self.addCleanup(os.unlink, self.address)
      listener.listen()
      with ThreadPoolExecutor(max_workers=1) as pool:
        received = pool.submit(serve)
        with mock.patch.object(os, "geteuid", return_value=os.geteuid() + 1):
          send()
        return received.result()

  def test_push_resolves_main_and_preserves_mirror_order(self):
    self.assertEqual(
      self.exchange(lambda: ci.push_main(self.root)),
      {"action": "push", "commit": self.sha, "destinations": self.origins},
    )

  def test_release_includes_separate_github_and_archive_identity(self):
    self.assertEqual(
      self.exchange(lambda: ci.dispatch(self.root, self.sha, True, self.archive)),
      {
        "action": "release",
        "commit": self.sha,
        "destinations": [*self.origins, self.github],
        "repository": "example/project",
        "sha256": hashlib.sha256(b"build").hexdigest(),
      },
    )

  def test_release_does_not_duplicate_github_mirror(self):
    self.origins.insert(0, self.github)
    request = self.exchange(
      lambda: ci.dispatch(self.root, self.sha, True, self.archive)
    )
    self.assertEqual(request["destinations"], self.origins)

  def test_unmodified_release_never_pushes(self):
    request = self.exchange(
      lambda: ci.dispatch(self.root, self.sha, False, self.archive)
    )
    self.assertEqual(request["destinations"], [])

  def test_extra_reply_bytes_are_not_acceptance(self):
    with self.assertRaises(ci.DeliveryError):
      self.exchange(lambda: ci.push_main(self.root), b"accepted\nx")

  def test_release_rejection_does_not_echo_remote(self):
    self.origins = ["https://token@mirror.example/repo"]
    with self.assertRaises(ci.DeliveryError) as failure:
      self.exchange(
        lambda: ci.dispatch(self.root, self.sha, True, self.archive),
        self.origins[0].encode(),
      )
    self.assertNotIn("token", str(failure.exception))

  def test_worker_cannot_supply_its_own_acknowledgement(self):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
      listener.bind(self.address)
      listener.listen()
      listener.settimeout(3)
      with ThreadPoolExecutor(max_workers=1) as pool:
        submitted = pool.submit(ci.push_main, self.root)
        client, _ = listener.accept()
        with client:
          client.settimeout(3)
          self.assertEqual(client.recv(1), b"")
        with self.assertRaises(ci.DeliveryError):
          submitted.result()

  def test_no_authority_no_delivery(self):
    with self.assertRaises(ci.DeliveryError):
      ci.push_main(self.root)
    del os.environ["EUKHE_DELIVERY_SOCKET"]
    with self.assertRaisesRegex(ci.DeliveryError, "EUKHE_DELIVERY_SOCKET"):
      ci.dispatch(self.root, self.sha, False, self.archive)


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
      for path in ("mise.toml", "rust-toolchain.toml", "tools/ci/toolchain.env"):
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
    self, *, rust="same", catalog="changed", receipt=None, gate_code=0, preflight_code=0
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
      head = "base"
      dirty = set()

      def inputs(path, sha, env):
        self.assertEqual(sha, head)
        self.assertFalse(dirty)
        return {
          "sha": sha,
          "machine": "machine-one",
          "sources": {"mise.toml": "pin-one"},
        }

      def git(*args):
        nonlocal head
        if args == ("rev-parse", "--git-common-dir"):
          return str(root / ".git")
        if args == ("rev-parse", "origin/main"):
          return "base"
        if args[:2] == ("-C", str(worktree)):
          if args[2] == "checkout":
            head = args[-1]
            dirty.clear()
          if args[2] == "diff":
            paths = args[args.index("--") + 1 :]
            return "\n".join(sorted(dirty.intersection(paths)))
          if args[2] == "commit":
            paths = args[args.index("--") + 1 :]
            dirty.difference_update(paths)
            if "rust-toolchain.toml" in paths:
              self.assertCountEqual(paths, ["rust-toolchain.toml", "flake.lock"])
              head = "rust"
            else:
              head = "candidate"
          if args[2:] == ("rev-parse", "HEAD"):
            return head
        if args[0] == "tag":
          return ""
        if args[0] == "log":
          return "feature"
        return ""

      def run(args, **kwargs):
        if args == [ci.sys.executable, "tools/release/rust_toolchain.py"]:
          self.assertEqual(kwargs["cwd"], str(worktree))
          self.assertFalse(dirty)
          if rust != "same":
            dirty.update(("rust-toolchain.toml", "flake.lock"))
          if rust == "failed" and kwargs["check"]:
            raise ci.subprocess.CalledProcessError(1, args)
        if "tools/release/models_dev.py" in args:
          self.assertEqual(head, "rust" if rust == "changed" else "base")
          dirty.add("src/integrations/models/catalog/models-dev.pin.json")
          if catalog == "failed":
            raise ci.subprocess.CalledProcessError(1, args)
          if catalog == "changed":
            dirty.add("src/integrations/models/tests/fixtures/catalog.v1.json")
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

      def dispatch(path, sha, refreshed, archive):
        self.assertEqual((sha, refreshed), (head, head != "base"))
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
        mock.patch.object(ci, "gate_inputs", side_effect=inputs),
        mock.patch.object(ci, "dispatch", side_effect=dispatch),
        mock.patch.object(ci.subprocess, "run", side_effect=run),
        mock.patch.object(ci.subprocess, "Popen", side_effect=Builder),
      ):
        result = ci.run()
        self.assertFalse(dirty)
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
    result, calls, _, saved = self.release(receipt=receipt)
    self.assertEqual(
      (result, calls, saved), (0, ["preflight", "package", "dispatch"], receipt)
    )

  def test_refresh_candidate_sha_must_match_receipt(self):
    stale = {
      "sha": "base",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    result, calls, _, saved = self.release(receipt=stale)
    self.assertEqual(
      (result, calls, saved["sha"]),
      (0, ["preflight", "package", "gate", "dispatch"], "candidate"),
    )

  def test_rust_refresh_requires_gate_even_when_catalog_keeps_pin(self):
    stale = {
      "sha": "base",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    for catalog in ("same", "failed", "changed"):
      with self.subTest(catalog=catalog):
        result, calls, _, saved = self.release(
          receipt=stale, rust="changed", catalog=catalog
        )
        self.assertEqual(result, 0)
        self.assertEqual(calls, ["preflight", "package", "gate", "dispatch"])
        self.assertEqual(saved["sha"], "candidate" if catalog == "changed" else "rust")

  def test_failed_rust_refresh_stops_before_reusing_base_gate(self):
    receipt = {
      "sha": "base",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "passed",
    }
    result, calls, summary, _ = self.release(
      receipt=receipt, rust="failed", catalog="same"
    )
    self.assertEqual((result, calls), (1, []))
    self.assertIn("FAILED: Rust refresh", summary)

  def test_rust_only_gate_failure_blocks_dispatch(self):
    result, calls, _, saved = self.release(rust="changed", catalog="same", gate_code=1)
    self.assertEqual(
      (result, calls, saved), (1, ["preflight", "package", "gate"], None)
    )

  def test_failed_record_on_same_sha_runs_full_gate(self):
    failed = {
      "sha": "candidate",
      "machine": "machine-one",
      "sources": {"mise.toml": "pin-one"},
      "result": "FAILED",
    }
    result, calls, _, saved = self.release(receipt=failed)
    self.assertEqual(
      (result, calls, saved),
      (
        0,
        ["preflight", "package", "gate", "dispatch"],
        {**failed, "result": "passed"},
      ),
    )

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
