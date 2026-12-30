import os
import pty
import re
import select
import subprocess
import termios
import time

from tools.ci import ram_map
from tools.research.turns import resident

CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")
PROBES = (
  (b"\x1b[6n", b"\x1b[1;1R"),
  (b"\x1b[?u", b"\x1b[?0u"),
  (b"\x1b[c", b"\x1b[?1;2c"),
)
ANSWER = b"The file contains 150 lines."


def interact(master: int, start: float) -> tuple[float, float]:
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
      os.write(master, b"ount the lines in notes.txt\r")
    if echo is not None and ANSWER in raw:
      text = b" ".join(CSI.sub(b"", raw).split())
      if not all(
        part in text
        for part in (
          b"> count the lines in notes.txt",
          b"ok read notes.txt - 151 lines",
          b"model faux-1",
        )
      ):
        raise RuntimeError(f"missing successful tool turn: {text[-1600:]!r}")
      return (echo - start) * 1000, (now - start) * 1000
  raise RuntimeError(f"incomplete interactive turn: {CSI.sub(b'', raw)[-1600:]!r}")


def measure(home: ram_map.Home) -> dict[str, float]:
  ram_map.sample_file(home)
  call, _ = ram_map.tool_turn(1, "notes.txt")
  home.env["EUKHE_FAUX_SCRIPT"] = home.script("turn", [call, {"text": ANSWER.decode()}])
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
    echo, turn = interact(master, start)
    return {
      "first_echo_ms": echo,
      "first_turn_ms": turn,
      **resident(home, "interactive"),
    }
  finally:
    os.close(slave)
    os.close(master)
