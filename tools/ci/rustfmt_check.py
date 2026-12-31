#!/usr/bin/env python3

import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor


def main(args: list[str]) -> int:
  formatter = os.environ.get("CHECK_RUSTFMT") or "rustfmt"
  files, flags = args[:-3], args[-3:]
  if (
    len(files) < 2
    or flags[0] != "--edition"
    or flags[2] != "--check"
    or not all(os.path.isabs(path) for path in files)
  ):
    return subprocess.call([formatter, *args])
  workers = min(6, os.cpu_count() or 1, len(files))
  batches = [[formatter, *files[i::workers], *flags] for i in range(workers)]
  with ThreadPoolExecutor(workers) as pool:
    codes = list(pool.map(subprocess.call, batches))
  return int(any(codes))


if __name__ == "__main__":
  sys.exit(main(sys.argv[1:]))
