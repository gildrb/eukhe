import os
import pty
import re
import select
import subprocess
import termios
import time
from pathlib import Path

from tools.ci import ram_map
from tools.research.turns import resident, workload

CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")
PROBES = (
  (b"\x1b[6n", b"\x1b[1;1R"),
  (b"\x1b[?u", b"\x1b[?0u"),
  (b"\x1b[c", b"\x1b[?1;2c"),
)


def interact(
  master: int, start: float, name: str, count: int, response: str
) -> tuple[float, float]:
  prompt = f"count the lines in {name}".encode()
  expected = response.encode()
  raw = bytearray()
  sent = False
  echo = None
  deadline = start + 10
  while select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
    chunk = os.read(master, 65536)
    now = time.monotonic()
    if not chunk or now > deadline:
      break
    offset = len(raw)
    raw.extend(chunk)
    for query, answer in PROBES:
      if raw.find(query, max(0, offset - len(query) + 1)) >= 0:
        os.write(master, answer)
    if not sent and b"\x1b[" in raw:
      os.write(master, b"c")
      sent = True
    if echo is None and b"> c" in CSI.sub(b"", raw):
      echo = now
      os.write(master, prompt[1:] + b"\r")
    if echo is not None and expected in raw:
      text = b" ".join(CSI.sub(b"", raw).split())
      if not all(
        part in text
        for part in (
          b"> " + prompt,
          f"ok read {name} - {count + 1} lines".encode(),
          b"model faux-1",
        )
      ):
        raise RuntimeError(f"missing successful tool turn: {text[-1600:]!r}")
      return (echo - start) * 1000, (now - start) * 1000
  raise RuntimeError(f"incomplete interactive turn: {CSI.sub(b'', raw)[-1600:]!r}")


def measure(home: ram_map.Home) -> dict[str, float]:
  notes = Path(ram_map.sample_file(home))
  name = f"notes-{workload(home).randbytes(6).hex()}.txt"
  count = len(notes.read_bytes().splitlines())
  notes.rename(notes.with_name(name))
  response = f"{name} contains {count} lines."
  call, _ = ram_map.tool_turn(1, name)
  home.env["EUKHE_FAUX_SCRIPT"] = home.script("turn", [call, {"text": response}])
  master, slave = pty.openpty()
  try:
    termios.tcsetwinsize(slave, (34, 110))
    start = time.monotonic()
    cli = subprocess.Popen(
      [home.eukhe],
      cwd=home.cwd,
      env=home.env,
      stdin=slave,
      stdout=slave,
      stderr=slave,
      start_new_session=True,
    )
    home.clients.append(cli)
    home.labels[cli.pid] = "tui"
    echo, turn = interact(master, start, name, count, response)
    return {
      "first_echo_ms": echo,
      "first_turn_ms": turn,
      **resident(home, "interactive"),
    }
  finally:
    os.close(slave)
    os.close(master)
