import os
import time

from tools.ci import ram_map

from tools.research.turns import text, transcript, workload


def measure(home: ram_map.Home) -> dict[str, float]:
  home.start()
  rng = workload(home)
  user = (
    f"Recover this exact user payload: durable round trip {rng.randbytes(8).hex()}."
  )
  answer = (
    f"Recovered assistant payload: {rng.randbytes(8).hex()} durable close and resume."
  )
  original = home.create("recovery", [{"text": answer}])
  home.turn(original, user)
  state = home.client.call({"type": "get_state", "activeSessionId": original})
  home.client.call({"type": "kill", "activeSessionId": original})
  home.stop()
  home.start()
  config = {
    "cwd": home.cwd,
    "sessionDir": os.path.join(home.agent_dir, "sessions"),
    "script": home.script("recovery-resume", [{"userText": True}]),
  }
  started = time.perf_counter()
  resumed = home.client.call(
    {"type": "create", "sessionPath": state["sessionFile"], "config": config}
  )
  active = resumed.get("activeSessionId") or resumed.get("id")
  if not active:
    raise RuntimeError(f"resume returned no active session: {resumed}")
  messages = transcript(home, active)
  elapsed = time.perf_counter() - started
  if [(m["role"], text(m)) for m in messages] != [
    ("user", user),
    ("assistant", answer),
  ]:
    raise RuntimeError("recovered messages do not match the saved conversation")
  return {"resume_ms": elapsed * 1000.0}
