#!/usr/bin/env python3

import io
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


if __name__ == "__main__":
  unittest.main()
