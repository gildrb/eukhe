#!/usr/bin/env python3
"""Type-check the macOS desktop backend before the expensive release gate."""

from __future__ import annotations

import os
import subprocess
import sys
import tomllib
from pathlib import Path

TARGET = "aarch64-apple-darwin"


def main() -> int:
  with Path("rust-toolchain.toml").open("rb") as toolchain_file:
    toolchain = tomllib.load(toolchain_file)["toolchain"]["channel"]
  # The caller runs in the release candidate worktree. Explicitly select its
  # pinned compiler even when the shell has a different toolchain override.
  env = os.environ.copy()
  env.pop("RUSTUP_TOOLCHAIN", None)
  env.pop("RUSTC", None)
  try:
    subprocess.run(
      ["rustup", "target", "add", "--toolchain", toolchain, TARGET],
      env=env,
      check=True,
    )
    subprocess.run(
      [
        "cargo",
        f"+{toolchain}",
        "check",
        "--locked",
        "-p",
        "eukhe-desktop",
        "--target",
        TARGET,
      ],
      env=env,
      check=True,
    )
  except (OSError, subprocess.CalledProcessError) as error:
    print(f"macOS preflight failed: {error}", file=sys.stderr)
    return 1
  return 0


if __name__ == "__main__":
  raise SystemExit(main())
