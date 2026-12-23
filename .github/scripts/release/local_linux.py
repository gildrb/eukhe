#!/usr/bin/env python3
"""Build the Linux x64 release from one commit in rootless Docker."""

from __future__ import annotations

import argparse
import json
import os
import re
import signal
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path

WORKFLOW = ".github/workflows/eukhe-release.yml"
IMAGE = "ghcr.io/gildrb/eukhe-build"
# https://static.rust-lang.org/rustup/archive/<RUSTUP_VERSION>/x86_64-unknown-linux-gnu/rustup-init.sha256
RUSTUP_INIT_SHA256 = "dda7234360b7f578ca8b0ddcb80145646fa61a67c1720a5abc7051b35c9fcb71"

# Rootless Docker can silently ignore limits without cgroup delegation.
SETUP = r"""
set -euo pipefail
if [[ ${EUKHE_CGROUP_DRIVER:-} != none ]] && [[ $(</sys/fs/cgroup/cpu.max) != [0-9]* || $(</sys/fs/cgroup/memory.max) != [0-9]* ]]; then
    echo 'Rootless Docker needs cgroup v2 with CPU and memory delegation' >&2
    exit 1
fi
export PATH="$HOME/.cargo/bin:$PATH"
"""

FETCH = (
  SETUP
  + r"""
mkdir src
cd src
tar --no-same-owner -xf -
init=/tmp/rustup-init
curl --proto '=https' --tlsv1.2 -fsSL -o "$init" \
    "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$TARGET/rustup-init"
echo "$RUSTUP_INIT_SHA256  $init" | sha256sum -c -
chmod +x "$init"
"$init" -y --no-modify-path --profile minimal --default-toolchain none
rustup toolchain install --no-self-update
rustup target add "$TARGET"
cargo fetch --locked --target "$TARGET"
"""
)

# Only the outer tar goes to stdout. The tag snapshot arrives on stdin.
BUILD = (
  SETUP
  + r"""
exec 3>&1 1>&2
cd src
cut -f2 | sed 's|^refs/tags/||' > /tmp/tags
cargo build --frozen -j 8 -p eukhe-build-info --bin eukhe-next-version
target/debug/eukhe-next-version < /tmp/tags | tee /tmp/version
VERSION=$(sed -n 's/^version=//p' /tmp/version)
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
export VERSION EUKHE_RELEASE_VERSION="$VERSION" COPYFILE_DISABLE=1
export RUSTFLAGS="--remap-path-prefix=$PWD=/eukhe --remap-path-prefix=$HOME/.cargo=/cargo -C link-arg=-Wl,--build-id"
cargo build --profile dist --frozen --target "$TARGET" -j 8 -p eukhe-cli --bin eukhe

scripts=.github/scripts/release
out=target/$TARGET/package
asset=eukhe-$VERSION-linux-x64
python3 "$scripts/split_debug.py" --binary "target/$TARGET/dist/eukhe" \
    --shipped "$out/eukhe" --out "$out" --version "$VERSION" --target "$TARGET"
[[ $("$out/eukhe" --version) == "$VERSION" ]]
max_glibc=$(objdump -T "$out/eukhe" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)
if [[ $(printf '%s\nGLIBC_2.35\n' "$max_glibc" | sort -Vu | tail -1) != GLIBC_2.35 ]]; then
    echo "binary requires $max_glibc"
    exit 1
fi
catalog=target/$TARGET/catalog-assets
python3 "$scripts/bundle_catalog.py" generate --out "$catalog"
python3 "$scripts/assemble_artifacts.py" --repo-root . --version "$VERSION" --target "$TARGET" \
    --binary "$out/eukhe" --decoder "$out/$asset.debug.gz" --catalog-assets "$catalog" --out-dir "$out"
python3 "$scripts/verify_release.py" --dist-dir "$out" --version "$VERSION" --target "$TARGET"
cd "$out"
printf '%s\n' "$EUKHE_BUILD_COMMIT" > release-sha.txt
tar -cf - "$asset.tar.gz" "$asset.debug.gz" SHA256SUMS manifest.json release-sha.txt >&3
"""
)


def pins(workflow: str) -> tuple[str, str]:
  digests = re.findall(
    rf"^ +image: {re.escape(IMAGE)}:jammy-\d{{8}}@(sha256:[a-f0-9]{{64}})$",
    workflow,
    re.M,
  )
  versions = re.findall(r"^ +RUSTUP_VERSION: (\d+\.\d+\.\d+)$", workflow, re.M)
  if len(digests) != 1 or len(versions) != 1:
    raise SystemExit(
      f"expected one pinned Linux image and rustup version in {WORKFLOW}"
    )
  return f"{IMAGE}@{digests[0]}", versions[0]


def build(sha: str, scratch: Path) -> Path:
  git = ["git", "--no-replace-objects"]
  commit, epoch = subprocess.check_output(
    [*git, "log", "-1", "--format=%H %ct", sha], text=True
  ).split()
  if commit != sha:
    raise SystemExit(f"not a commit: {sha}")
  image, rustup = pins(
    subprocess.check_output([*git, "show", f"{sha}:{WORKFLOW}"], text=True)
  )

  # An empty CLI config keeps host proxies and registry credentials out.
  host = os.environ.get("DOCKER_HOST", f"unix:///run/user/{os.getuid()}/docker.sock")
  if not host.startswith("unix:///"):
    raise SystemExit("expected a local Docker socket")
  docker = ["docker", "--host", host, "--config", str(scratch)]
  options = subprocess.check_output(
    [*docker, "info", "--format", "{{json .SecurityOptions}}"]
  )
  if "name=rootless" not in json.loads(options):
    raise SystemExit("the release requires rootless Docker")
  cgroup_driver = subprocess.check_output(
    [*docker, "info", "--format", "{{.CgroupDriver}}"], text=True
  ).strip()
  run = [
    *docker,
    "run",
    "-i",
    "--platform=linux/amd64",
    "--cpus=8",
    "--memory=32g",
    "--cap-drop=ALL",
    "--security-opt=no-new-privileges",
    "--log-driver=none",
    "--workdir=/root",
    "-e",
    "TARGET=x86_64-unknown-linux-gnu",
    "-e",
    "CARGO_INCREMENTAL=0",
    "-e",
    f"EUKHE_CGROUP_DRIVER={cgroup_driver}",
  ]
  fetch = f"{scratch.name}-fetch"
  dist = f"{scratch.name}-dist"
  bundle = scratch / "linux-x64.tar"
  # One anonymous volume holds source, toolchain and dependencies. Remove
  # its offline user first, then its owner, even if the gate cancels us.
  with ExitStack() as cleanup:
    cleanup.callback(subprocess.run, [*docker, "rm", "-fv", fetch], check=True)
    with subprocess.Popen(
      [*git, "archive", "--format=tar", sha], stdout=subprocess.PIPE
    ) as archive:
      subprocess.run(
        [
          # slirp4netns forwards the host's DNS. Docker's default
          # resolv.conf drops localhost and leaves only tailnet DNS.
          *run,
          "--name",
          fetch,
          "--volume=/root",
          "--dns=10.0.2.3",
          "-e",
          f"RUSTUP_VERSION={rustup}",
          "-e",
          f"RUSTUP_INIT_SHA256={RUSTUP_INIT_SHA256}",
          image,
          "bash",
          "-c",
          FETCH,
        ],
        stdin=archive.stdout,
        check=True,
      )
    if archive.returncode:
      raise SystemExit(f"git archive failed for {sha}")
    tags = subprocess.check_output([*git, "ls-remote", "--tags", "--refs", "github"])
    cleanup.callback(subprocess.run, [*docker, "rm", "-fv", dist], check=True)
    with bundle.open("wb") as output:
      subprocess.run(
        [
          *run,
          "--name",
          dist,
          "--volumes-from",
          fetch,
          "--network=none",
          "--pull=never",
          "-e",
          f"EUKHE_BUILD_COMMIT={sha}",
          "-e",
          f"SOURCE_DATE_EPOCH={epoch}",
          image,
          "bash",
          "-c",
          BUILD,
        ],
        input=tags,
        stdout=output,
        check=True,
      )
  return bundle


def cancel(signum: int, _frame: object) -> None:
  raise SystemExit(128 + signum)


def main() -> None:
  parser = argparse.ArgumentParser(description=__doc__)
  parser.add_argument("--sha", required=True, type=str.lower)
  parser.add_argument("--output", required=True, type=Path)
  args = parser.parse_args()
  if not re.fullmatch(r"[a-f0-9]{40}", args.sha):
    parser.error("--sha must be a full commit SHA")
  if not args.output.is_absolute() or args.output.suffix != ".tar":
    parser.error("--output must be an absolute .tar path")
  signal.signal(signal.SIGTERM, cancel)
  with tempfile.TemporaryDirectory(prefix="eukhe-x64-", dir=args.output.parent) as tmp:
    build(args.sha, Path(tmp)).replace(args.output)


if __name__ == "__main__":
  main()
