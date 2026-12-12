#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

env -i HOME="$HOME" PATH="$PATH" USER="$USER" LANG=C.UTF-8 CARGO_NET_OFFLINE=true \
  cargo nextest run -p eukhe-core --lib -E 'test(durable::optchat::tests::)' >&2

# Count working sources, including new files before the experiment commits them.
python3 - <<'PY'
import re
import subprocess
from collections import Counter
from pathlib import Path

excluded = {
    'autoresearch.sh', 'bend/core.bend', 'crates/eukhe-bend/c/core.c',
    'crates/eukhe-bend/src/entries.rs', 'crates/eukhe-ai/src/models_generated.rs',
}
markers = {ext: b'//' for ext in ('rs', 'ts', 'tsx', 'c', 'h')}
markers.update({ext: b'#' for ext in ('bend', 'py', 'sh', 'nu', 'nix')})
branch = re.compile(rb'\b(if|elif|match|case|while|for|catch|except)\b|=>|&&|\|\||\?')
files = subprocess.check_output(['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard'])
lines = Counter()
branches = 0
for name in files.decode().split('\0'):
    path = Path(name)
    ext = path.suffix[1:]
    if ext not in markers or name in excluded or path.is_symlink() or not path.is_file():
        continue
    with path.open('rb') as source:
        for line in source:
            code = line.strip()
            if code and not code.startswith(markers[ext]):
                lines[ext] += 1
                branches += len(branch.findall(code.split(b' ' + markers[ext], 1)[0]))
print(f'METRIC sloc={sum(lines.values())}')
print(f'METRIC branches={branches}')
print(f'METRIC rust={lines["rs"]}')
print(f'METRIC bend={lines["bend"]}')
PY
