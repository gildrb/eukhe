---
name: eukhe-contract
description: "Check owner intent before changing frozen inputs or laws."
scope: ["tool:edit", "tool:write"]
globs: ["**/verification/spec/**", "**/verification/laws/**", "**/verification/LAWS.bend", "**/verification/LAWS.lock"]
repeatGap: 8
condition: '\S'
---

Apply skill://eukhe-maintenance and read `proofs.md`. Preserve the frozen contract unless the owner requested a change. If so, revise the spec and laws first, then code and fills, run `make lock` and the full checks and verdict. Never weaken a law to pass. If already covered, proceed.
