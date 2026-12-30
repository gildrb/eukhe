---
name: eukhe-coherence
description: "Design or review eukhe features, ownership, task outcomes and defaults."
---

Start with the task the user wants finished. The agent acts; the runtime establishes what happened. A conversation is history, a worker is an executor, and neither is the task. Ask: what evidence justifies this decision?

1. Name the user-visible outcome and a case that disproves it. Walk the ordinary path from a fresh install without custom rules, skills or tuning. Extensions add capabilities, never repairs for missing core behavior. Add a setting only for conflicting needs you can demonstrate, never to make users reconcile two designs.
2. Trace the decision from facts to one owner to every affected caller. Bend decides modeled policy; Rust observes, persists and acts. Clients render the result. If the owner lacks a fact, repair that boundary. Don't recreate the decision in a view, plugin, retry handler or second ledger.
3. Follow the same task through delegation, budget exhaustion, cancellation and restart. Which work is still owed? Which effects already happened? Preserve identity, provenance and limits. Reject stale replies. Invalidate evidence when the work or criteria change; never repeat an irreversible effect to find out whether it ran.
4. Distinguish outstanding work, missing evidence, a counterexample and sufficient evidence. Idleness isn't completion. A passing check cannot outweigh demonstrated failure. Keep the owner's checks protected; report what discovered checks cannot establish. Change the model before changing any verdict, exit code or label.
5. Exercise the counterexample at the owner and at an affected consumer. Compare the same task and revision across CLI, TUI, SDK and child reports where applicable. Wording may differ; facts and outcome must agree. If a separate path is still needed, name the distinct guarantee it serves.

For verified completion, ask what the judge disproved. A current `AttackOutcome::Fails` against the code under test refutes completion even with green checks. Return the evidence for repair under the shared V7 cap. If unresolved at termination, report `Failed`, never done; turn exit 0 into 1 and preserve any nonzero exit. `Survived` for a replacement alone exposes a gap in the checks, not a failure of the original: uncertified (3). Use current evidence only; don't invent a check or store another verdict.

Example: a pause command succeeds after a newer resume observation. The acknowledgement says the command ran, not that the worker is paused now. Use the owning roster for both the display and the next action.
