import sys
import tomllib
import unittest

from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.release.rust_toolchain import advance


class RustPinTests(unittest.TestCase):
  def test_patch_then_minor_preserve_components_and_profile(self):
    pin = (
      '[toolchain]\nchannel = "1.99.0"\nprofile = "minimal"\ncomponents = ["clippy"]\n'
    )
    patch, refresh = advance(pin, "1.99.1")
    self.assertFalse(refresh)
    self.assertEqual(tomllib.loads(patch)["toolchain"]["channel"], "1.99.1")
    minor, refresh = advance(patch, "1.100.0")
    self.assertTrue(refresh)
    self.assertEqual(
      tomllib.loads(minor)["toolchain"],
      {"channel": "1.100.0", "profile": "minimal", "components": ["clippy"]},
    )
    self.assertEqual(advance(minor, "1.100.0"), (minor, False))

  def test_never_downgrade_or_follow_a_floating_or_preview_channel(self):
    for latest in ("1.99.9", "1.101.0-beta.1", "stable", "1.101"):
      with self.subTest(latest=latest), self.assertRaises(ValueError):
        _ = advance('[toolchain]\nchannel = "1.100.1"\n', latest)


if __name__ == "__main__":
  _ = unittest.main()
