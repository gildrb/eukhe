# Eukhe

Eukhe is a coding agent and embeddable runtime with built-in mutation testing.

A coding agent can finish a task incorrectly even when every test passes. Eukhe runs the acceptance checks on the final code. If they pass, it can inject faults into temporary copies of the changed code and measure which faults the checks catch.

Tasks can run unattended within time and cost limits. Eukhe reports what the agent completed, which checks passed and what remains unfinished.

[Install](#install) | [Use](#use) | [Embed](#embedding)

## Verification

<p align="center"><b>Task:</b> "sort the list"<br><img src=".github/media/sort-1.webp" width="640" alt="Sixteen bars sort in four rounds; the agent says done; the check fills each bar blue from left to right: checks passed"><br><i>The agent says done. The check passes.</i></p>

<p align="center"><b>Next task:</b> "make the sort faster"<br><img src=".github/media/sort-2.webp" width="640" alt="The faster sort takes two rounds and leaves two bars swapped; the agent says done; the check stops red at the pair; the agent swaps them back"><br><i>Two values are out of order. The task goes back to the agent.</i></p>

<p align="center"><b>Would the check catch a broken sort?</b><br><img src=".github/media/sort-3.webp" width="640" alt="Eukhe drops the last merge round on purpose; the check stops red where the two halves meet; the break is undone and the check passes"><br><i>Eukhe omits the last merge in a copy of the code. The check catches the fault.</i></p>

The task owner sets the acceptance checks. The agent cannot change or skip them. A failed check sends the evidence back to the agent for another attempt. Three consecutive failures end the task as `failed`.

Passing the checks and showing that they catch faults are separate results. By default, a command check that catches fewer than 80% of the injected faults is weak. The report then says `checks passed, not certified`.

## Install

```sh
# macOS (Apple Silicon), Linux (x64, arm64)
curl -fsSL https://eukhe.com/install | sh
```

## Use

```sh
cd project
eukhe                                                     # start; /login at the first start
eukhe -p --accept-cmd 'npm test' "fix the failing tests"  # script; exit 0 only when all checks pass
```

In a session, `/accept cmd --protect tests/app.test.js npm test` sets a check. Then type the task. `eukhe --help` shows all commands.

## Autonomous execution

### Time and cost limits

<p align="center"><img src=".github/media/sort-limit.webp" width="640" alt="A $5 budget with $1 kept for the report; each round reserves its cost, spends, frees the rest; the third round would need the kept money and does not start; the report says two rounds done, two left"><br><i><code>/budget set cost=5 time=2h</code>: a step that needs the money kept for the report does not start.</i></p>

Each step reserves its maximum cost before it starts. The report gives the work done, the work not done and the limit that stopped it.

### Crash recovery

<p align="center"><img src=".github/media/sort-crash.webp" width="640" alt="The run stops in the middle of a round; it starts again with the completed rounds in place; the interrupted round runs again; the check passes"><br><i>After a crash, completed steps stay complete. An interrupted step runs again when that is safe.</i></p>

Eukhe settles an interrupted step from its evidence: the file content, the git ref or the job exit. A step that is not safe to repeat is treated as not run, and the run continues. `/effects` shows these steps.

### Parallel work

<p align="center"><img src=".github/media/sort-split.webp" width="640" alt="The agent gives each half of the list to a child; both children sort their half at the same time; the halves come back and the agent merges them; the check passes"><br><i>Two child agents each sort one half at the same time. The parent agent merges the halves.</i></p>

Each child works in its own jj workspace, seeded from the parent's files. A parent can set the checks of a child. Each child can delegate within its scope; run budgets bound the work. Workflows queue work at the configured concurrency and retain completed results across failed stages and restarts. A run reserves paths before it writes them; `/undo` refuses a restore while another run holds a path in the workspace.

### Run report

At the end, one report gives the agent's final answer and the result of each check, and one message lists each irreversible effect that ran, such as a push.

`/undo` puts the files back to their state at the start of the last prompt and names the irreversible effects that it cannot undo. `/diff` shows what changed since the last prompt started.

## Continual refinement

`/refine` uses evidence from a session to revise prompt notes, memories, skills, subagent instructions and reusable workflows. Changes stay local to the session by default. `/refine --global` makes them available across sessions.

## Embedding

- **Rust:** `eukhe-sdk` runs sessions in the host process without a daemon.
- **TypeScript:** the [`eukhe` package](crates/eukhe-sdk/ts/README.md) starts the local agent and streams typed events and run reports.
- **Other languages:** `eukhe acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com) over standard input and output.

The [SDK guide](crates/eukhe-sdk/README.md) includes setup and examples.

## Runtime correctness

Eukhe uses Bend to specify and prove properties of runtime decisions, including when a check is strong enough and when an autonomous run should continue. The [specification](spec/README.md) lists the properties and their proofs. These proofs cover the decision rules, not the code an agent writes.

## Limitations

There is no sandbox. Code that the agent runs has the user's permissions and can change the files that a check reads; a check fails on a change only to its `--protect` files. A check that finds the breaks can pass on wrong code that is not similar to a break, for example a hard-coded answer. `/undo` does not restore files that `.gitignore` ignores, files over 16 MiB or nested repositories. A model request that a crash interrupts is not sent again, and its reserved cost stays counted until its usage is known. A limit that is not set has no maximum.

## Credits

Eukhe is a fork of Prime Intellect's [Prime Agent](https://github.com/PrimeIntellect-ai/prime-agent), built on Mario Zechner's [pi](https://github.com/earendil-works/pi). The memory design is Victor Taelin's [OptChat](https://gist.github.com/VictorTaelin/91837951a5ce5b38f341ec1ba1df6449) and [OptMem](https://github.com/VictorTaelin/OptMem). The edit tools, the tokenizers and the harness design come from [oh-my-pi](https://github.com/can1357/oh-my-pi), the attention-head line salience design is inspired by Stencil's [Spotlight](https://stencil.so/blog/spotlight), and the Claude tokenizer vocabulary comes from Sander Land's [ctok](https://github.com/sanderland/ctok). Made by [Gil Rodrigues](https://gildrb.com). Notices: [THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES).

## License

MIT. See [LICENSE](LICENSE).
