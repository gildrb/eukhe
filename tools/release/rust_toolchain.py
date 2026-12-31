import os
import re
import shutil
import subprocess
import sys
import tomllib
from contextlib import ExitStack
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PIN = ROOT / "rust-toolchain.toml"


def version(text: str) -> tuple[int, ...]:
  if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", text):
    raise ValueError(f"expected an exact stable Rust release, got {text!r}")
  return tuple(map(int, text.split(".")))


def advance(pin: str, latest: str) -> tuple[str, bool]:
  current: str = tomllib.loads(pin)["toolchain"]["channel"]
  before, after = version(current), version(latest)
  if after < before:
    raise ValueError(f"refusing to downgrade Rust from {current} to {latest}")
  if current == latest:
    return pin, False
  updated = pin.replace(f'channel = "{current}"', f'channel = "{latest}"')
  if tomllib.loads(updated)["toolchain"]["channel"] != latest:
    raise ValueError(f"cannot update channel in {PIN}")
  return updated, before[:2] != after[:2]


def refresh() -> None:
  env = {k: v for k, v in os.environ.items() if k not in ("RUSTUP_TOOLCHAIN", "RUSTC")}

  def run(*args: str) -> None:
    _ = subprocess.run(args, cwd=ROOT, env=env, check=True)

  def output(*args: str) -> str:
    return subprocess.check_output(args, cwd=ROOT, env=env, text=True).strip()

  run(
    "rustup",
    "toolchain",
    "install",
    "stable",
    "--profile",
    "minimal",
    "--no-self-update",
  )
  latest = output("rustup", "run", "stable", "rustc", "--version").split()[1]
  current = PIN.read_text()
  updated, minor_changed = advance(current, latest)
  if current == updated:
    print(f"Rust {latest} is current")
    return

  with ExitStack() as rollback:
    for path in (PIN, ROOT / "flake.lock", ROOT / "MODULE.bazel.lock"):
      _ = rollback.callback(path.write_bytes, path.read_bytes())
    _ = PIN.write_text(updated)
    run("rustup", "toolchain", "install", "--no-self-update")
    if minor_changed:
      run("nix", "flake", "update", "nixpkgs")
    system = output(
      "nix", "eval", "--raw", "--impure", "--expr", "builtins.currentSystem"
    )
    run("nix", "eval", "--raw", f".#checks.{system}.eval.drvPath")
    run(
      shutil.which("bazelisk") or "bazel",
      "--batch",
      "--noworkspace_rc",
      "build",
      "--nobuild",
      "--lockfile_mode=update",
      "//src/protocol/theme:unit_tests",
    )
    _ = rollback.pop_all()
  print(f"Updated Rust to {latest}")


if __name__ == "__main__":
  try:
    refresh()
  except (OSError, ValueError, subprocess.CalledProcessError) as error:
    sys.exit(f"Rust refresh failed: {error}")
