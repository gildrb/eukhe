---
name: embed-eukhe
description: "Embed Eukhe in apps via the Node.js/TypeScript SDK or ACP over stdio."
---

# Embed Eukhe

Eukhe uses local daemon sessions over `eukhe acp` (Agent Client Protocol, JSON-RPC 2.0 lines on stdin/stdout). Each turn reports answer, checks and irreversible effects that ran.

- `package.json`, Node.js >= 22 or TypeScript: use the npm library `eukhe` (section 2). The CLI is a separate binary.
- Python, Go, Rust or another language: use ACP directly (section 3).
- Supported: macOS (Apple Silicon), Linux (x64, arm64). On Windows, stop and report that Eukhe does not run there.
- Check `eukhe --version` before spawning ACP. Minimum 0.10.81: run `eukhe update` on older versions, which treat `acp` as a chat prompt and spend a model request.

## 2. Node.js and TypeScript

1. Add the package with the project's package manager (the lockfile decides): `npm install eukhe`, `pnpm add eukhe` or `yarn add eukhe`.
2. Keep a supported installed binary. If absent, `npx eukhe install` checks SHA256SUMS and installs `~/.local/bin/eukhe` without root.
3. Code: start one `Eukhe` per process at startup, one session per conversation, close both on shutdown.

```ts
import { Eukhe, EukheError } from "eukhe";

const eukhe = await Eukhe.start({ cwd: projectDir }); // the directory the agent works in
try {
  const session = await eukhe.session(); // or { model: "<provider>/<model-id>" }
  for await (const event of session.prompt(task)) {
    switch (event.$) {
      case "Text": process.stdout.write(event.text); break;
      case "ToolCallStart": console.error(`> ${event.title}`); break;
      case "RunReport": console.error(event.report.label, event.report.ran); break;
      case "TurnEnd": console.error(event.stopReason); break;
    }
  }
} catch (error) {
  if (!(error instanceof EukheError)) throw error; // narrows to the failures: switch on error.$
  switch (error.$) {
    case "NotLoggedIn": console.error(`run once: ${error.login.command}`); break;
    case "TooOld": console.error(`eukhe ${error.found} < ${error.minimum}: run ${error.updateCommand}`); break;
    default: console.error(`${error.$}: ${error.message}`);
  }
} finally {
  await eukhe.close();
}
```

- Events (`event.$`): `Text`, `Thinking`, `ToolCallStart`, `ToolCallUpdate`, `ToolCallEnd`, `Plan`, `RunReport`, then always `TurnEnd` last.
- `Eukhe.start` throws `NotInstalled` with `installCommand` or `TooOld` with `updateCommand` before launching. Without a login, `eukhe.session()` throws `NotLoggedIn`.
- Leaving the `for await` loop cancels the turn; `session.cancel()` does too.
- HTTP server streaming turns: copy the shape of https://github.com/gildrb/eukhe/blob/main/crates/eukhe-sdk/ts/examples/sse-server.ts (Server-Sent Events, one session per request, cancel on disconnect).
- Session calls: `session.budget`, `session.acceptance`, `session.undo()`, `session.diff()`, `session.effects()`. Read `node_modules/eukhe/README.md` before using them.
- A model id that the agent lacks throws `UnknownModel` with `available`; pick from that list.

## 3. Any other language: ACP over stdio

1. If absent, install with `curl -fsSL https://eukhe.com/install | sh` (or `nix run github:gildrb/eukhe`).
2. Prefer the language's ACP client library (agentclientprotocol.com); otherwise use JSON lines below.
3. Spawn `eukhe acp` with project cwd; one JSON object per line.

```python
import json, subprocess

agent = subprocess.Popen(["eukhe", "acp"], cwd=project, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

def send(message):
    agent.stdin.write(json.dumps(message) + "\n")
    agent.stdin.flush()

def request(id, method, params, on_update=print):
    send({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    for line in agent.stdout:
        message = json.loads(line)
        if message.get("id") == id and "method" not in message:
            if "error" in message:
                raise RuntimeError(message["error"])  # code -32000: data.login.command
            return message["result"]
        if message.get("method") in ("session/update", "_eukhe/run_report"):
            on_update(message)
        elif "method" in message and "id" in message:  # a request to the client
            send({"jsonrpc": "2.0", "id": message["id"], "error": {"code": -32601, "message": "unsupported"}})

request(1, "initialize", {"protocolVersion": 1, "clientCapabilities": {}})
session = request(2, "session/new", {"cwd": project, "mcpServers": []})["sessionId"]
result = request(3, "session/prompt", {"sessionId": session, "prompt": [{"type": "text", "text": task}]})
```

- Answer text: `session/update` with `params.update.sessionUpdate == "agent_message_chunk"`, text in `params.update.content.text`.
- `_eukhe/run_report` arrives once per turn, before the `session/prompt` response (`stopReason`).
- `session/request_permission` asks before an irreversible effect; answering `-32601` lets every effect run without asking again.
- `session/cancel` (a notification) stops the turn; the prompt then answers `stopReason: "cancelled"`.
- One session per process at a time; start another `eukhe acp` for a second.
- Every method, update and `_eukhe/` extension (budget, acceptance, undo, diff, effects): https://github.com/gildrb/eukhe/blob/main/crates/eukhe-sdk/README.md#acp. JSON Schema: https://github.com/gildrb/eukhe/blob/main/crates/eukhe-sdk/acp.schema.json.

## Login

A model provider login is a step for a person, once per machine: `eukhe login <provider>` (a browser sign-in), or an API key on stdin (`printf %s "$KEY" | eukhe login openai`). `eukhe login --json` lists the providers and which are logged in.

- Check `eukhe login --json`; when nothing is logged in, finish the integration and end the final answer with the exact `eukhe login <provider>` command.
- Never write an API key into code, config or the repository, and never ask for one in chat.

## Done when

- The project builds and its existing tests pass.
- A smoke run prompts `Reply with exactly: OK` and sees the text `OK`, a run report and `end_turn`; without a login, it sees `NotLoggedIn` (TypeScript) or `-32000` with `data.login` (ACP), and the final answer names the login command.
- The final answer lists the files added and the commands a person still runs (install, login).
