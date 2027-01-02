import time

from tools.ci import ram_map
from tools.research.turns import text, tool_result, transcript, workload

PARENT_CODE = (
  "a = await rlm.spawn('child task', name='kid-a')\n"
  "b = await rlm.spawn('child task', name='kid-b')\n"
  "for h in (a, b):\n"
  "  rows = await rlm.collect(h, timeout_ms=15000)\n"
  "  if len(rows) != 1 or not rows[0].settled or rows[0].status != 'done' or rows[0].answer_preview != 'child complete':\n"
  "    raise RuntimeError(f'child not completed: {rows}')\n"
  "print('CHILDREN_OK')"
)
PARENT_PAYLOAD = "CHILDREN_OK\n"


def check(messages, tool, payload, final):
  (result,) = [m for m in messages if m["role"] == "toolResult"]
  output = tool_result(result, tool)
  if tool == "read":
    output = output.partition("\n")[2]
  if output.rstrip("\n") != payload.rstrip("\n"):
    raise RuntimeError(f"unexpected {tool} payload: {output!r}")
  if not any(m.get("role") == "assistant" and text(m) == final for m in messages):
    raise RuntimeError(f"missing final assistant text {final!r}")


def measure(home: ram_map.Home) -> dict[str, float]:
  payload = f"release artifact {workload(home).randbytes(8).hex()}"
  with open(f"{home.cwd}/release.txt", "w") as stream:
    stream.write(payload)
  home.start()
  session = home.create(
    "s",
    [
      {
        "content": [
          {
            "type": "toolCall",
            "id": "call_1",
            "name": "python",
            "arguments": {"code": PARENT_CODE},
          }
        ]
      },
      {"text": "both kids answered"},
    ],
    child=[
      {
        "content": [
          {
            "type": "toolCall",
            "id": "child_call",
            "name": "read",
            "arguments": {"path": "release.txt"},
          }
        ]
      },
      {"text": "child complete"},
    ],
  )
  start = time.perf_counter()
  home.turn(session, "spawn two kids")
  elapsed = (time.perf_counter() - start) * 1000
  check(transcript(home, session), "python", PARENT_PAYLOAD, "both kids answered")
  children = [sid for sid in home.worker_pids() if sid != session]
  if len(children) != 2:
    raise RuntimeError(f"expected two child workers, got {children}")
  for child in children:
    check(transcript(home, child), "read", f"1:{payload}", "child complete")
  return {"children_ms": elapsed}
