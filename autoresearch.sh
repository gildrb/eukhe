#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"

build() {
  cargo build --release --locked --offline --quiet --target-dir target "$@"
}
build -p eukhe-cli --bin eukhe -p eukhe-tui --bin eukhe-tui-replay
build -p eukhe-core --example session_open_bench

export UV_OFFLINE=1 UV_PROJECT_ENVIRONMENT="$PWD/target/research-venv"
uv sync --no-config --locked --quiet --inexact --group kernel --group dev \
  --python 3.14 --project src/runtime/kernel
skills=()
for manifest in skills/*/pyproject.toml; do
  skills+=(--editable "${manifest%/*}")
done
uv pip install --no-config --quiet --python "$UV_PROJECT_ENVIRONMENT/bin/python" \
  --no-deps --no-index --no-build-isolation "${skills[@]}"

exec bwrap --die-with-parent --unshare-net --unshare-pid --ro-bind / / \
  --proc /proc --dev /dev --tmpfs /tmp --setenv TMPDIR /tmp \
  --setenv PYTHONHASHSEED 0 --setenv TZ UTC -- python3 -B -m tools.research.benchmark
