---
name: eukhe-coherence
description: "Review changes that decide task outcomes or expose session authority."
scope: ["tool:edit", "tool:write"]
globs: ["*.rs", "*.bend", "*.ts", "*.tsx", "*.py"]
repeatGap: 8
condition:
  - '\bAttackOutcome::(?:Fails|Survived)\b'
  - '\b(?:AcceptanceLabel|CheckVerdict|TaskExit|RunEnd|RlmChildVerdict|SessionWorkerState|BudgetScope|SessionStorage)::'
  - '(?i)\b(?:fn|def|function|enum|struct|class|type|interface)\s+\w*(?:verdict|outcome|acceptance|task_?state|worker_?state|admission|exit_?code)\w*\b'
  - '\bpub\s+(?:async\s+)?fn\s+(?:harness|commit|deps|ledger|registry|budget)\s*[(<]'
---

Apply skill://eukhe-coherence before retrying this change. What evidence justifies the decision, and who owns it? Use that owner for every affected caller. Test a case where an apparently successful operation leaves the task unfinished or refuted. If already covered, proceed without repeating the analysis.
