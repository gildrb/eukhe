#!/usr/bin/env python3

import io
import os
import tempfile
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import patch

import ci_local


class LawsLockTestCase(unittest.TestCase):
  def test_missing_lock_fails_even_when_the_skill_allows_an_unlocked_tree(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      (root / "verification").mkdir()
      errors = io.StringIO()
      with patch.object(ci_local, "ROOT", root), redirect_stderr(errors):
        with self.assertRaises(ci_local.Failed):
          ci_local.check_laws_lock(tmp)
      self.assertIn("verification/LAWS.lock is missing", errors.getvalue())


class PushTests(unittest.TestCase):
  def test_only_clean_success_for_identical_inputs_within_one_push_is_shared(self):
    state = {"git status": "", "git rev-parse": "head"}

    def output(*args):
      return state.get(" ".join(args[:2]), "version")

    with (
      tempfile.TemporaryDirectory() as scope,
      patch.object(ci_local, "output", side_effect=output),
      patch.object(ci_local, "tests_touched") as tests,
      patch.dict(os.environ, PRE_COMMIT_REMOTE_BRANCH="refs/heads/main"),
    ):

      def push(base="base"):
        os.environ["EUKHE_PUSH_SCOPE"] = scope
        ci_local.push_tests([], base, "head")

      tests.side_effect = ci_local.Failed(1)
      with self.assertRaises(ci_local.Failed):
        push()
      tests.side_effect = None
      push()
      push()
      self.assertEqual(tests.call_count, 2)
      push("other")
      with patch.dict(os.environ, RUSTFLAGS="-C opt-level=1"):
        push()
      state["git status"] = "?? new.rs"
      push()
      state["git status"] = ""
      ci_local.push_tests([], "base", "head")
      self.assertEqual(tests.call_count, 6)


if __name__ == "__main__":
  unittest.main()
