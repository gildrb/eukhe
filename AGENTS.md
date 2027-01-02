# Eukhe

Build eukhe for recursive self-improvement (RSI). **The laws are the enduring asset. The implementation is replaceable.** Stronger models may propose larger changes, never redefine success.

Humans define intent. Before implementation, formally specify the entire harness in Bend. Ask: could every law pass while eukhe still violates that intent? Turn each missing constraint into a law. Formally verify the specification’s invariants and prove the shipped decisions satisfy them across reachable histories, including races, retries, cancellation and restart. Proof counts do not establish coverage. Rust observes and acts on Bend’s decisions; never duplicate them. Test observations and effects through real callers.

Make state machines explicit. Use mutually exclusive variants so invalid states are unrepresentable. One-way transitions consume the old state and return its successor.

Never hardcode examples as answers or invent thresholds. Derive decisions from observed inputs, explicit policy or external contracts. Prove the rule. Verify real callers on inputs chosen independently of the implementer. A demo proves only that example.

Keep tests only for algorithmic logic, boundary I/O and integration flows. Each must catch a plausible wrong result, transition or effect. Delete tests that only pin copy, defaults, wiring or implementation details.

Use autoresearch to shrink eukhe to its essential core and remove bottlenecks as models improve. Compare isolated proposals against the same frozen baseline, workloads and constraints. Candidates must not control the evaluator. Keep a change only if independent verification preserves every guarantee and confirms a measurable gain in simplicity, quality, speed or cost. Otherwise keep the baseline.

Decide, act, report. Ask only when evidence cannot resolve the goal. Never add approval prompts or waits to a run; enforce limits and protected verification instead. Keep first paint and interactive frames off disk sync and background bookkeeping. Local by default: no telemetry, uploads or unlisted network traffic.

A current counterexample refutes completion; a faulty replacement only challenges the checks. An interruption or authorization to push does not resolve a failed requirement. Preserve frozen specifications, protected checks and session recovery. For an owner-requested contract change, update the spec, laws, implementation and proofs together, then run `make lock` and verify. Never weaken a gate to pass.

Local CI, no PRs. Never bypass hooks or add co-author trailers. Use ambient git identity; report if absent. Never override it except in throwaway test repos; the golden corpus may pin dates. No push, publish or deploy without authorization. Show user-facing copy before pushing. README edits only on request. Call the product eukhe; other harness names belong only in README Credits and THIRD-PARTY-NOTICES, not comparisons, comments or commit messages.
