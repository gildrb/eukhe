import json
import time

from tools.ci import ram_map
from tools.research.turns import text as message_text, tool_result, transcript, workload


def measure(home: ram_map.Home) -> dict[str, float]:
  home.start()
  lanes = []
  rng = workload(home)
  for i in range(3):
    name = f"lane-{i}"
    text = f"{name} {rng.randbytes(32).hex()}"
    with open(f"{home.cwd}/{name}.txt", "w", encoding="utf-8") as stream:
      stream.write(text)
    answer = f"{name} read and verified"
    responses = [
      {
        "content": [
          {"type": "text", "text": f"Reading {name}."},
          {
            "type": "toolCall",
            "id": f"call-{i}",
            "name": "read",
            "arguments": {"path": f"{name}.txt"},
          },
        ]
      },
      {"text": answer},
    ]
    lanes.append((name, text, answer, f"check {name}", home.create(name, responses)))
  start = time.perf_counter()
  for _, _, _, prompt, session in lanes:
    home.client.call({"type": "prompt", "activeSessionId": session, "message": prompt})
  for *_, session in lanes:
    home.client.call({"type": "wait_for_idle", "activeSessionId": session})
  parallel_ms = (time.perf_counter() - start) * 1000
  for i, (name, text, answer, prompt, session) in enumerate(lanes):
    messages = transcript(home, session)
    if messages[-1]["role"] != "assistant" or message_text(messages[-1]) != answer:
      raise RuntimeError(f"{name} answer mismatch")
    users = [message_text(m) for m in messages if m["role"] == "user"]
    if users != [prompt]:
      raise RuntimeError(f"{name} user history mismatch: {users}")
    (result,) = [m for m in messages if m["role"] == "toolResult"]
    rendered = tool_result(result, "read")
    header, sep, body = rendered.partition("\n")
    prefix = f"[{name}.txt#"
    tag = (
      header[len(prefix) : -1]
      if header.startswith(prefix) and header.endswith("]")
      else ""
    )
    if not (
      result["toolCallId"] == f"call-{i}"
      and sep
      and body == f"1:{text}"
      and len(tag) == 4
      and all(c in "0123456789ABCDEF" for c in tag)
    ):
      raise RuntimeError(f"{name} read mismatch: {rendered!r}")
    encoded = json.dumps(messages, ensure_ascii=False)
    if answer not in encoded or any(f"lane-{j}" in encoded for j in range(3) if j != i):
      raise RuntimeError(f"{name} history isolation failed")
  return {"parallel_ms": parallel_ms}
