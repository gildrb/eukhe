#!/usr/bin/env bash
# Autoresearch harness: minimize the total cl100k tokens of the Rust and
# Bend source (crates/**/*.rs and every *.bend, target/ excluded) while
# every gate stays green. Deterministic: fixed file set, no network (uv
# runs offline from cached wheels), no clock in the metric.
set -euo pipefail
cd "$(dirname "$0")"

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
# A deterministic git identity for the tests' throwaway repositories: no
# host signing, no host excludes, no agent sockets in the clean env.
export GIT_CONFIG_GLOBAL="$PWD/target/autoresearch-gitconfig"
export GIT_CONFIG_SYSTEM=/dev/null
mkdir -p "$PWD/target"
printf '[user]\n\tname = eukhe autoresearch\n\temail = autoresearch@eukhe.invalid\n' > "$GIT_CONFIG_GLOBAL"
env -i HOME="$HOME" PATH="$PATH" USER="$USER" LANG="$LANG" GIT_CONFIG_GLOBAL="$GIT_CONFIG_GLOBAL" GIT_CONFIG_SYSTEM=/dev/null \
  cargo nextest run --workspace --profile pre-push --no-fail-fast \
    -E 'not test(the_invocations_daemon_socket_is_discovered_outside_the_socket_dir)' 2>&1 | tail -4
cargo test --workspace --doc --quiet 2>&1 | tail -4
python3 /Users/gilrodrigues/.agents/skills/bend/scripts/gate.py . --lock-only 2>&1 | tail -2

# The metric: exact tokens over the baseline's file set. Single process:
# a pool of workers dies under memory pressure mid-run.
uv run --offline --python 3.13 --with tiktoken python - <<'PY'
import os
import tiktoken

def sources():
    out = []
    for root, dirs, files in os.walk('.'):
        for skip in ('target', '.git', 'node_modules'):
            if skip in dirs:
                dirs.remove(skip)
        for name in files:
            path = os.path.join(root, name)
            if name.endswith('.bend') or (name.endswith('.rs') and path.startswith('./crates/')):
                out.append(path)
    return sorted(out)

enc = tiktoken.get_encoding('cl100k_base')
tokens = 0
size = 0
files = sources()
for path in files:
    with open(path, 'rb') as f:
        text = f.read().decode('utf-8', errors='replace')
    tokens += len(enc.encode(text, disallowed_special=()))
    size += os.path.getsize(path)
print(f'METRIC tokens={tokens}')
print(f'METRIC bytes={size}')
print(f'files={len(files)}')
PY
