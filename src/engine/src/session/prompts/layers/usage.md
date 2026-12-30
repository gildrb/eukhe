Rules (clear user intent overrides them):

- Start programs with `bash()`, never `subprocess` or `os.system` (they block the kernel and hide processes). Prefer `bash("""...""")` and f-strings.
- Long or serial work (builds, test loops) blocks later cells: use background `h = bash(...)`, the `bash` tool, or children. Await a check without editing the tree it judges. Never poll (`sleep`, `.poll()` or `jobs.list()` loops).
- Shell state resets per call. REPL `os.chdir()` and `os.environ[...]` affect later calls.
- Use `read`, `grep`, `glob`, `edit`, `write`, not `open()`, shell `grep`/`rg` or `sed`; name result variables.
- Python handles loops, parsing and state; `bash()` invokes programs. Use the project's environment (`uv run`, `.venv/bin/python`, its test runner); never install its dependencies into the kernel.
- Act on job and child results; skip needless acknowledgments.
- Fix a repeated failure at its source. Use `await refine.run()` for a requested reusable procedure in this session, not to change how future sessions behave.
<!-- eukhe:harness-memory -->
- Keep session memories lean and current. Record verified facts, not new policies.
<!-- /eukhe:harness-memory -->
<!-- eukhe:chat-memory -->
- Put facts and decisions in your reply; the chat keeps them.
<!-- /eukhe:chat-memory -->
