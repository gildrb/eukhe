#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

env -i HOME="$HOME" PATH="$PATH" USER="$USER" LANG=C.UTF-8 CARGO_NET_OFFLINE=true \
  CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}" \
  NEXTEST_TEST_THREADS=2 cargo nextest run --locked --no-tests fail \
  -p eukhe-core --lib -E 'test(durable::optchat::tests::)' >&2

# Count the Rust sources the hand-written crates carry: no Bend tree (laws, proofs, the
# compiled core and its generated artifacts) and no generated files the crates own.
python3 - <<'PY'
import re
import subprocess
from collections import Counter
from pathlib import Path

excluded = {
    'crates/eukhe-bend/c/core.c',
    'crates/eukhe-bend/src/entries.rs',
    'crates/eukhe-ai/src/models_generated.rs',
}
branch = re.compile(rb'\b(if|else if|match|while|for|catch)\b|=>|&&|\|\||\?')
files = subprocess.check_output(['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard'])
lines = Counter()
branches = Counter()
production = re.compile(r'crates/[^/]+/src/.+\.rs$')
fixtures = re.compile(r'/(tests|benches|examples)/|/(tests|[^/]+_tests?|[^/]+_generated)\.rs$')
for name in files.decode().split('\0'):
    path = Path(name)
    if path.suffix != '.rs' or name in excluded or path.is_symlink() or not path.is_file():
        continue
    areas = ['test' if '/tests/' in name or name.endswith('_tests.rs') else 'src']
    with path.open('rb') as source:
        if production.fullmatch(name) and not fixtures.search(name):
            if b'@generated' not in source.peek(500)[:500]:
                areas.append('production')
        sloc = hits = 0
        for line in source:
            code = line.strip()
            # A `//` line comment carries no control flow; a string or doc comment is counted.
            if not code or code.startswith(b'//'):
                continue
            sloc += 1
            hits += len(branch.findall(code.split(b' //', 1)[0]))
        for area in areas:
            lines[area] += sloc
            branches[area] += hits
print(f'METRIC sloc={lines["src"] + lines["test"]}')
print(f'METRIC branches={branches["src"] + branches["test"]}')
print(f'METRIC production_branches={branches["production"]}')
print(f'METRIC production_sloc={lines["production"]}')
print(f'METRIC rust_src={branches["src"]}')
print(f'METRIC rust_test={branches["test"]}')
print(f'METRIC rust_sloc={lines["src"]}')
print(f'METRIC rust_test_sloc={lines["test"]}')
PY
