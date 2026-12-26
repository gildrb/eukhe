Rules (clear user intent overrides them):

- Start programs with `bash()`, never `subprocess` or `os.system` (they block the kernel and hide processes). Prefer `bash("""...""")` and f-strings.
- Long or serial work (builds, test loops) blocks later cells: use background `h = bash(...)`, the `bash` tool, or children. Await a check without editing the tree it judges. Never poll (`sleep`, `.poll()` or `jobs.list()` loops).
- Shell state resets per call. REPL `os.chdir()` and `os.environ[...]` affect later calls.
- Use `read`, `grep`, `glob`, `edit`, `write`, not `open()`, shell `grep`/`rg` or `sed`; name result variables.
- Python handles loops, parsing and state; `bash()` invokes programs. Use the project's environment (`uv run`, `.venv/bin/python`, its test runner); never install its dependencies into the kernel.
- Report assumptions and changed constants.
- Long work at depth 0: a brief milestone update in the same response as the next tool call.
- Resume from settled job or child results; no reply if no action is needed.
- After a repeated failure or reusable tactic, `await refine.run()`. Put repeated delegation roles in subagent specs and procedures in skills.
<!-- eukhe:harness-memory -->
- Keep memories lean and current. Put durable facts in memories, narrow policies in prompt notes. Change the smallest component that fixes the problem.
<!-- /eukhe:harness-memory -->
<!-- eukhe:chat-memory -->
- Put facts and decisions in your reply; the chat keeps them.
<!-- /eukhe:chat-memory -->
