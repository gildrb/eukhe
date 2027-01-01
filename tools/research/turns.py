import base64
import json
import os
import time
from pathlib import Path
from random import Random
from typing import TypedDict

from tools.ci import ram_map


class Message(TypedDict):
  role: str
  content: str | list[dict[str, str]]
  toolName: str
  toolCallId: str
  isError: bool


def resident(home: ram_map.Home, name: str) -> dict[str, float]:
  snap = ram_map.sample(home.pids(), home.labels)
  workers = 3 if name in ("children", "parallel") else 2 if name == "acp" else 1
  if len(snap.get("daemon", [])) != 1 or len(snap.get("worker", [])) != workers:
    raise RuntimeError(f"{name} expected daemon and {workers} workers: {list(snap)}")
  fields = [proc for group in snap.values() for proc in group]
  return {
    f"{name}_pss_mib": sum(p["Pss"] for p in fields) / ram_map.KB,
    f"{name}_anon_mib": sum(p["Pss_Anon"] for p in fields) / ram_map.KB,
  }


def transcript(home: ram_map.Home, session: str) -> list[Message]:
  return home.client.call({"type": "get_messages", "activeSessionId": session})[
    "messages"
  ]


def text(message: Message) -> str:
  content = message["content"]
  if isinstance(content, str):
    return content
  return "".join(block["text"] for block in content if block["type"] == "text")


def tool_result(message: Message, name: str) -> str:
  if (
    message["role"] != "toolResult"
    or message["toolName"] != name
    or message["isError"] is not False
  ):
    raise RuntimeError(f"expected successful {name}, received {str(message)[:500]}")
  return text(message)


def workload(home: ram_map.Home) -> Random:
  path = Path(home.path)
  seed = os.environ.get("EUKHE_AUTORESEARCH_SEED", "")
  return Random(f"{seed}:{path.name}")


def measure(home: ram_map.Home) -> dict[str, float]:
  rng = workload(home)
  notes = Path(home.cwd) / "notes.txt"
  source = [f"line {n}: {rng.randbytes(22).hex()}" for n in range(150)]
  original = "\n".join(source) + "\n"
  notes.write_text(original)
  lines = [f"{n}:{line}" for n, line in enumerate(source, 1)]
  count = 12
  steps = []
  rows = {}
  for i in range(count):
    call, answer = ram_map.tool_turn(i, notes.name)
    if not i % 2:
      payload = rng.randbytes(30).hex()
      rows[i] = [f"row {n}: {payload}" for n in range(50)]
      call["content"][1]["arguments"]["code"] = (
        f"rows = [f'row {{n}}: {payload}' for n in range(50)]\nprint('\\n'.join(rows))"
      )
    steps.extend((call, answer))
  home.start()
  session = home.create("work", steps)
  prompts = [f"turn {i}: check the notes" for i in range(count)]
  start = time.perf_counter()
  home.turn(session, prompts[0])
  warm = time.perf_counter()
  for prompt in prompts[1:]:
    home.turn(session, prompt)
  end = time.perf_counter()
  messages = transcript(home, session)
  if len(messages) != count * 4:
    raise RuntimeError(
      f"expected {count * 4} messages, got {[m['role'] for m in messages]}"
    )
  if notes.read_text() != original:
    raise RuntimeError("read workload changed its input file")
  for i, prompt in enumerate(prompts):
    user, request, tool, answer = messages[i * 4 : i * 4 + 4]
    if (user["role"], request["role"], answer["role"]) != (
      "user",
      "assistant",
      "assistant",
    ):
      raise RuntimeError(f"incorrect message order at turn {i}")
    expected = steps[i * 2 + 1]["text"]
    if (
      not isinstance(expected, str)
      or text(user) != prompt
      or text(answer).strip() != expected.strip()
    ):
      raise RuntimeError(f"prompt or response mismatch at turn {i}")
    result = tool_result(tool, "read" if i % 2 else "python").splitlines()
    if tool["toolCallId"] != f"call_{i}" or (
      result[1:] != lines if i % 2 else result != rows[i]
    ):
      raise RuntimeError(
        f"tool output mismatch at turn {i}: {result[:2]} ... {result[-1:]}"
      )
  path = Path(home.cwd) / "session.html"
  exporting = time.perf_counter()
  home.client.call(
    {"type": "export_html", "activeSessionId": session, "outputPath": str(path)}
  )
  export_ms = (time.perf_counter() - exporting) * 1000
  blob = (
    path.read_bytes()
    .split(b'session-data" type="application/json">', 1)[1]
    .split(b"<", 1)[0]
  )
  data = json.loads(base64.b64decode(blob.strip(), validate=True))
  exported = [
    entry["message"] for entry in data["entries"] if entry["type"] == "message"
  ]
  if [(m["role"], text(m)) for m in exported] != [
    (m["role"], text(m)) for m in messages
  ]:
    raise RuntimeError("exported transcript differs from daemon history")
  return {
    "kernel_turn_ms": (warm - start) * 1000,
    "warm_turns_ms": (end - warm) * 1000,
    "export_ms": export_ms,
  }
