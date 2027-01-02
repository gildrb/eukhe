#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/build" "$work/stage"
export UV_OFFLINE=1 UV_PROJECT_ENVIRONMENT=/tmp/build/venv
export CARGO_TARGET_DIR=/tmp/build/target
sandbox=(
  bwrap --die-with-parent --new-session --unshare-net --unshare-pid --ro-bind / /
  --proc /proc --dev /dev --tmpfs /tmp --ro-bind "$PWD" "$PWD" --chdir "$PWD"
  --setenv TMPDIR /tmp --setenv PYTHONHASHSEED 0 --setenv TZ UTC
)
cargo_home=$(realpath "${CARGO_HOME:-$HOME/.cargo}")
uv_cache=$(realpath "$(uv cache dir --no-config)")
"${sandbox[@]}" --bind "$work/build" /tmp/build \
  --overlay-src "$cargo_home" --tmp-overlay "$cargo_home" \
  --overlay-src "$uv_cache" --tmp-overlay "$uv_cache" \
  -- bash tools/research/build.sh >&2

evaluator=(python3 -ISB -X pycache_prefix=/tmp/bytecode -c '
import sys, types
from pathlib import Path
tools = sys.modules["tools"] = types.ModuleType("tools")
tools.__path__ = [str(Path.cwd() / "tools")]
from tools.research import benchmark
root = Path("/tmp/stage")
if sys.argv[1] == "stage":
    benchmark.stage(root)
else:
    benchmark.main(root / "dist/eukhe")
')
sandbox+=(--ro-bind "$work/build" /tmp/build)
"${sandbox[@]}" --bind "$work/stage" /tmp/stage -- "${evaluator[@]}" stage >&2
"${sandbox[@]}" --ro-bind "$work/stage" /tmp/stage -- "${evaluator[@]}" measure
