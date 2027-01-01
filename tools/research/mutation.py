from pathlib import Path
import time

from tools.ci import ram_map
from tools.research.turns import text, tool_result, transcript, workload


def _verify(home: ram_map.Home, session: str, content: str) -> None:
  project = Path(home.cwd)
  if (project / "mutation.txt").read_bytes() != content.encode():
    raise RuntimeError("write tool did not persist the expected bytes")
  messages = transcript(home, session)
  write, bash = [m for m in messages if m["role"] == "toolResult"]
  tool_result(write, "write")
  if content.rstrip() not in tool_result(bash, "bash"):
    raise RuntimeError("bash did not observe the written file")
  if messages[-1]["role"] != "assistant" or text(messages[-1]) != "Mutation verified.":
    raise RuntimeError("missing final mutation response")


def measure(home: ram_map.Home) -> dict[str, float]:
  rng = workload(home)
  content = "".join(f"row-{i:03d} = {rng.randbytes(5).hex()}\n" for i in range(48))
  responses = [
    {
      "content": [
        {"type": "text", "text": "Writing."},
        {
          "type": "toolCall",
          "id": "call-write",
          "name": "write",
          "arguments": {"path": "mutation.txt", "content": content},
        },
      ]
    },
    {
      "content": [
        {"type": "text", "text": "Verifying."},
        {
          "type": "toolCall",
          "id": "call-bash",
          "name": "bash",
          "arguments": {"script": "cat mutation.txt"},
        },
      ]
    },
    {"text": "Mutation verified."},
  ]
  home.start()
  session = home.create("mutation", responses)
  start = time.perf_counter()
  home.turn(session, "Write mutation.txt and verify its bytes with bash.")
  elapsed = time.perf_counter() - start
  _verify(home, session, content)
  return {"mutation_ms": elapsed * 1000}
