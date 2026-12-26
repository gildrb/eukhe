---
name: skill-creator
description: "Choose skill vs tool vs subagent; create, review, trim or install Eukhe skills."
---

# Skill Creator

1. Choose the surface. Procedure or judgment: Markdown skill (default). Actions, live data, typed results or enforced preconditions: Python skill function or MCP tool with actionable refusals. Parallel work, excess context or conflicting tools/instructions: subagent spec plus a skill that says when to spawn it; return a compact result. Only facts needed every turn belong in the prompt.
2. Check existing triggers; extend the matching skill or distinguish overlapping ones. `name` and `description` appear every turn. Use request vocabulary and state when and why to load; fit the trigger in the first 80 characters (prompt preview; file limit 1024 bytes).
3. Choose location: package work in its `skills/`; personal workflows in `~/.eukhe/skills/<name>/`; otherwise `.eukhe/skills/<name>/`. Report the chosen path.
4. `SKILL.md` (~2 KB) holds steps, judgment and failure handling. Link `references/`, `scripts/`, `assets/` only for relevant signatures, fields or long examples. Remove steps no eval needs, behavior the model already gets right and guidance another skill or the prompt owns.
5. `evals/cases.jsonl`: about 10 golden cases, one `{"prompt": ..., "expect_skill": ..., "expect": ...}` per line. Include near misses expecting another skill or `null`.
6. Verify loading: [format, frontmatter and checks](./references/format.md). An unquoted `: ` in a description breaks YAML. For callable kernel skills use [Python package detection and verification](./references/python-skills.md).
