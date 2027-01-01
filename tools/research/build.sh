#!/usr/bin/env bash
set -euo pipefail

build() {
  cargo build --release --locked --offline --quiet --target-dir "$CARGO_TARGET_DIR" "$@"
}
build -p eukhe-cli --bin eukhe -p eukhe-tui --bin eukhe-tui-replay
build -p eukhe-core --example session_open_bench

uv sync --no-config --locked --quiet --group kernel --group dev \
  --python 3.14 --project src/runtime/kernel
skills=()
for manifest in skills/*/pyproject.toml; do
  skills+=(--editable "${manifest%/*}")
done
uv pip install --no-config --quiet --python "$UV_PROJECT_ENVIRONMENT/bin/python" \
  --no-deps --no-index --no-build-isolation "${skills[@]}"
