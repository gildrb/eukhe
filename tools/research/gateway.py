import json
import os
import subprocess
import time
from pathlib import Path

from tools.ci import ram_map

ACCOUNT = "+15550000001"
LEFT = "+15550000002"
RIGHT = "+15550000003"
RULES = (
  "[Signal reply rules: ASD-STE100 Simplified Technical English. Lead with the answer. "
  "Max 8 short lines. Max 20 words per sentence. No filler, no prose, no tables. "
  "Markdown bold/code only.]\n\n"
)


def measure(home: ram_map.Home) -> dict[str, float]:
  directory = Path(home.path)
  outgoing = directory / "outgoing"
  incoming = directory / "incoming"
  os.mkfifo(outgoing)
  os.mkfifo(incoming)
  peer = directory / "signal-cli"
  peer.write_text(f"#!/bin/sh\ncat '{incoming}' &\nexec cat >'{outgoing}'\n")
  peer.chmod(0o700)
  settings = {
    "account": ACCOUNT,
    "allow": [LEFT, RIGHT],
    "cliPath": str(peer),
    "cwd": home.cwd,
  }
  (Path(home.agent_dir) / "settings.json").write_text(
    json.dumps({"gateway": {"signal": settings}})
  )
  home.start()
  script = home.script("signal", [{"userText": True}] * 2)
  proc = subprocess.Popen(
    [home.eukhe, "gateway", "--daemon-socket", home.socket],
    cwd=home.cwd,
    env=dict(home.env, EUKHE_FAUX_SCRIPT=script, RUST_LOG="error"),
    stdin=subprocess.DEVNULL,
    stdout=subprocess.DEVNULL,
    start_new_session=True,
  )
  home.clients.append(proc)
  turns = (
    (LEFT, "amber", RULES + "amber"),
    (RIGHT, "indigo", RULES + "indigo"),
    (LEFT, "crimson", RULES + "amber\n\n" + RULES + "crimson"),
  )
  with outgoing.open() as requests, incoming.open("w", buffering=1) as replies:
    start = time.perf_counter()
    for stamp, (sender, prompt, expected) in enumerate(turns, 1700000000001):
      envelope = {
        "source": sender,
        "sourceNumber": sender,
        "sourceDevice": 1,
        "timestamp": stamp,
        "dataMessage": {"timestamp": stamp, "message": prompt},
      }
      event = {
        "jsonrpc": "2.0",
        "method": "receive",
        "params": {"account": ACCOUNT, "envelope": envelope},
      }
      replies.write(json.dumps(event) + "\n")
      for line in requests:
        frame = json.loads(line)
        method = frame["method"]
        if method not in ("send", "sendTyping", "sendReceipt"):
          raise RuntimeError(f"unexpected gateway method {method}")
        result = {"timestamp": stamp + 100} if method == "send" else {}
        replies.write(
          json.dumps({"jsonrpc": "2.0", "id": frame["id"], "result": result}) + "\n"
        )
        if method == "send":
          sent = frame["params"]
          if sent["recipient"] != [sender] or sent["message"] != expected:
            raise RuntimeError(f"incorrect gateway reply: {sent}")
          break
      else:
        raise RuntimeError("gateway closed before replying")
    return {"gateway_ms": (time.perf_counter() - start) * 1000}
