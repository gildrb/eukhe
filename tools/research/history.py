import json
import math
import subprocess
import time
from pathlib import Path
from statistics import median

from tools.ci import ram_map


SENTINEL = "Audit complete: 400 batches verified."


def _transcript(path: Path) -> None:
  model = {"provider": "faux", "model": "faux-1", "api": "faux:1"}
  usage = {
    "input": 1200,
    "output": 64,
    "cacheRead": 0,
    "cacheWrite": 0,
    "totalTokens": 1264,
    "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0},
  }
  with path.open("w", encoding="utf-8") as stream:
    parent = None
    timestamp = 1767225600000

    def emit(kind: str, key: str, **fields: object) -> None:
      nonlocal parent
      entry = {"type": kind, "id": key, **fields}
      if kind != "session":
        entry["parentId"] = parent
        parent = key
      _ = stream.write(json.dumps(entry, ensure_ascii=False) + "\n")

    def message(
      key: str, role: str, text: str, *blocks: object, **fields: object
    ) -> None:
      nonlocal timestamp
      timestamp += 1000
      content = [{"type": "text", "text": text}, *blocks]
      emit(
        "message",
        key,
        message={"role": role, "timestamp": timestamp, "content": content, **fields},
      )

    emit("session", "history", version=3, cwd="/tmp", timestamp="2026-01-01T00:00:00Z")
    emit("model_change", "model", provider=model["provider"], modelId=model["model"])
    for i in range(400):
      if i == 380:
        emit(
          "compaction",
          "summary",
          summary="360 batches verified.",
          firstKeptEntryId="u360",
          tokensBefore=480000,
        )
      name = f"results/batch-{i}.log"
      message(
        f"u{i}",
        "user",
        f"Review `{name}` for missing translations and checksum failures.",
      )
      call = {
        "type": "toolCall",
        "id": f"read{i}",
        "name": "read",
        "arguments": {"path": name},
      }
      message(
        f"c{i}",
        "assistant",
        "I’ll inspect the validation log.",
        call,
        **model,
        usage=usage,
        stopReason="toolUse",
      )
      log = "\n".join(
        f"batch={i} record={j:04} locale=ja-JP title=東京 checksum=valid missing=0 warnings=0"
        for j in range(64)
      )
      message(
        f"r{i}",
        "toolResult",
        log,
        toolName="read",
        toolCallId=call["id"],
        isError=False,
      )
      result = f"**Batch {i}**: all 64 records passed. No missing translations or invalid checksums."
      if i == 399:
        result += "\n\n" + SENTINEL
      message(f"a{i}", "assistant", result, **model, usage=usage, stopReason="stop")


def measure(home: ram_map.Home) -> dict[str, float]:
  path = Path(home.path) / "history.jsonl"
  _transcript(path)

  def run(binary: str, *args: str) -> bytes:
    command = [Path(home.eukhe).with_name(binary), path, *args]
    proc = subprocess.run(command, cwd=home.cwd, env=home.env, capture_output=True)
    if proc.returncode:
      raise RuntimeError(
        f"{binary} exited {proc.returncode}: {proc.stderr.decode(errors='replace')}"
      )
    return proc.stdout

  lines = run("session_open_bench").decode().splitlines()[1:]
  if len(lines) != 8:
    raise RuntimeError(f"Expected eight history passes, got {len(lines)}")
  times: list[float] = []
  for i, line in enumerate(lines):
    fields = {}
    for token in line.split():
      key, sep, value = token.partition("=")
      if not sep:
        continue
      if key in fields:
        raise RuntimeError(f"History pass {i} repeated {key}")
      fields[key] = value
    expected = {
      "pass": str(i),
      "parity": "exact",
      "cache_hit": "true" if i else "false",
    }
    if not expected.items() <= fields.items():
      raise RuntimeError(f"History pass {i} failed parity or cache oracle: {line}")
    try:
      elapsed = float(fields["elapsed_ms"])
    except (KeyError, ValueError) as error:
      raise RuntimeError(f"History pass {i} has no valid elapsed_ms") from error
    if not math.isfinite(elapsed) or elapsed < 0:
      raise RuntimeError(f"History pass {i} has invalid elapsed_ms: {elapsed}")
    times.append(elapsed)

  start = time.perf_counter()
  frame = run("eukhe-tui-replay", "--frame", "120x40")
  replay = run("eukhe-tui-replay", "--frame", "120x40")
  render_ms = (time.perf_counter() - start) * 1000 / 2
  if SENTINEL.encode() not in frame or frame != replay:
    raise RuntimeError(
      "History replay missed the final answer or produced inconsistent frames"
    )
  return {
    "history_ms": times[0],
    "cached_history_ms": median(times[1:]),
    "render_ms": render_ms,
  }
