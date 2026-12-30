---
name: eukhe-completion
description: "Don't infer task completion from process state or a passing check alone."
scope: text
repeatGap: 4
condition: |-
  (?imx) ^ \s* (?:
    all \s+ (?:[\d,]+ \s+)? (?:tests|checks) \s+ pass(?:ed)?
    | (?:the \s+)? (?:build|command) \s+ (?:passed|succeeded|exited \s+ (?:with \s+)? 0)
    | (?:the \s+)? (?:agent|worker|session) \s+ is \s+ idle
    | (?:there \s+ are \s+)? (?:no|0|zero) \s+ (?:agents|jobs) (?: \s+ (?:are|is))? (?: \s+ running)?
  ) [,.]? \s+ (?:so|therefore|which \s+ (?:means|proves)) \s+
  (?:(?:the \s+)? (?:task|work|feature|implementation|architecture|migration) \s+ is \s+
    | we(?: \s+ are | ['’]re) \s+ )?
  (?:fully \s+)? (?:done|complete|verified|finished) \b
---

Apply skill://eukhe-coherence. Compare the requested result with the current evidence, outstanding work and any counterexample. Report only what the checks establish. Continue unfinished work; don't turn an idle process or a green command into a task verdict.
