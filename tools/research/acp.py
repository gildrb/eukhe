import json
import os
import subprocess
import time
from collections.abc import Mapping
from typing import IO, cast

from tools.ci import ram_map
from tools.research.turns import workload


def connect(home: ram_map.Home, cwd: str, script: str):
  proc = subprocess.Popen(
    [home.eukhe, "--mode", "acp", "--daemon-socket", home.socket],
    cwd=cwd,
    env=dict(home.env, EUKHE_FAUX_SCRIPT=script),
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    start_new_session=True,
  )
  home.clients.append(proc)
  stdin = cast(IO[bytes], proc.stdin)
  stdout = cast(IO[bytes], proc.stdout)

  def request(
    number: int, method: str, params: Mapping[str, object], expected: str = ""
  ) -> dict[str, object]:
    frame = {"jsonrpc": "2.0", "id": number, "method": method, "params": params}
    stdin.write(json.dumps(frame).encode() + b"\n")
    stdin.flush()
    chunks: list[str] = []
    for line in stdout:
      message = json.loads(line)
      if "id" not in message and "method" in message:
        event = message["params"]
        if method == "session/prompt" and event.get("sessionId") != params["sessionId"]:
          raise RuntimeError(
            f"ACP update for wrong session during request {number}: {event}"
          )
        if message["method"] == "session/update":
          update = event["update"]
          if update["sessionUpdate"] == "agent_message_chunk":
            chunks.append(update["content"]["text"])
        continue
      if message.get("id") != number or "result" not in message:
        raise RuntimeError(f"ACP {method} request {number} failed: {message}")
      answer = "".join(chunks)
      if answer != expected:
        raise RuntimeError(
          f"ACP request {number} expected {expected!r}, received {answer!r}"
        )
      return message["result"]
    raise RuntimeError(f"ACP closed stdout during {method} request {number}")

  init = request(1, "initialize", {"protocolVersion": 1, "clientCapabilities": {}})
  if init.get("protocolVersion") != 1:
    raise RuntimeError(f"ACP version negotiation failed: {init}")
  session = request(2, "session/new", {"cwd": cwd, "mcpServers": []})
  return request, session["sessionId"]


def conversation(home: ram_map.Home, left, right):
  rng = workload(home)
  history = {}
  for peer in (left, right, left):
    prompt = rng.randbytes(8).hex()
    history.setdefault(peer, []).append(prompt)
    yield peer, prompt, "\n\n".join(history[peer])


def measure(home: ram_map.Home) -> dict[str, float]:
  other = os.path.join(home.path, "second-project")
  os.mkdir(other)
  script = home.script("acp", [{"userText": True}] * 2)
  prompts = list(conversation(home, left=True, right=False))
  start = time.perf_counter()
  left, first = connect(home, home.cwd, script)
  right, second = connect(home, other, script)
  if not first or not second or first == second:
    raise RuntimeError(
      f"ACP expected distinct sessions, received {first!r} and {second!r}"
    )
  for number, (is_left, text, expected) in enumerate(prompts, 3):
    request, session = (left, first) if is_left else (right, second)
    params = {"sessionId": session, "prompt": [{"type": "text", "text": text}]}
    result = request(number, "session/prompt", params, expected)
    if result.get("stopReason") != "end_turn":
      raise RuntimeError(f"ACP prompt {number} did not finish: {result}")
  return {"acp_ms": (time.perf_counter() - start) * 1000}
