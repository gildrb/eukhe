#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

env -i HOME="$HOME" PATH="$PATH" USER="$USER" LANG=C.UTF-8 CARGO_NET_OFFLINE=true \
  cargo nextest run -p eukhe-core --lib -E 'test(durable::optchat::tests::)' >&2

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
for name in files.decode().split('\0'):
    path = Path(name)
    if path.suffix != '.rs' or name in excluded or path.is_symlink() or not path.is_file():
        continue
    area = 'test' if '/tests/' in name or name.endswith('_tests.rs') else 'src'
    with path.open('rb') as source:
        for line in source:
            code = line.strip()
            # A `//` line comment carries no control flow; a string or doc comment is counted.
            if not code or code.startswith(b'//'):
                continue
            lines[area] += 1
            branches[area] += len(branch.findall(code.split(b' //', 1)[0]))
print(f'METRIC sloc={sum(lines.values())}')
print(f'METRIC branches={sum(branches.values())}')
print(f'METRIC rust_src={branches["src"]}')
print(f'METRIC rust_test={branches["test"]}')
print(f'METRIC rust_sloc={lines["src"]}')
print(f'METRIC rust_test_sloc={lines["test"]}')
PY
