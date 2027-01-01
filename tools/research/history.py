import json
import math
import os
import subprocess
import time
from pathlib import Path
from statistics import median

from tools.ci import ram_map
from tools.research.turns import workload


def _transcript(path: Path, sentinel: str) -> tuple[list[dict[str, object]], str]:
  expected: list[dict[str, object]] = []
  batches, retained, compact = 400, 360, 380
  model = {"provider": "faux", "model": "faux-1", "api": "faux:1"}
  usage = {
    "input": 1200,
    "output": 64,
    "cacheRead": 0,
    "cacheWrite": 0,
    "totalTokens": 1264,
    "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0},
  }

  def log_name(batch: int) -> str:
    return f"results/batch-{batch}.log"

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
      row = {"role": role, "timestamp": timestamp, "content": content, **fields}
      emit("message", key, message=row)
      if i >= retained:
        expected.append(row)

    emit("session", "history", version=3, cwd="/tmp", timestamp="2026-01-01T00:00:00Z")
    emit("model_change", "model", provider=model["provider"], modelId=model["model"])
    for i in range(batches):
      if i == compact:
        summary = f"{retained} batches verified."
        tokens = compact * usage["input"]
        emit(
          "compaction",
          "summary",
          timestamp="2026-01-01T00:00:00Z",
          summary=summary,
          firstKeptEntryId=f"u{retained}",
          tokensBefore=tokens,
        )
        expected.insert(
          0,
          {
            "role": "compactionSummary",
            "summary": summary,
            "tokensBefore": tokens,
            "retainedMessageCount": len(expected),
            "timestamp": 1767225600000,
          },
        )
      name = log_name(i)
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
      if i == batches - 1:
        result += "\n\n" + sentinel
      message(f"a{i}", "assistant", result, **model, usage=usage, stopReason="stop")
  return expected, log_name(batches - 1)


def _passes(reader, writer, expected: list[dict[str, object]]) -> dict[str, float]:
  if reader.readline() != b"ready\n":
    raise RuntimeError("history reader did not become ready")
  times = []
  for i in range(8):
    request = os.urandom(16).hex().encode()
    start = time.perf_counter()
    writer.write(request + b"\n")
    writer.flush()
    response = reader.readline()
    elapsed = (time.perf_counter() - start) * 1000
    if not math.isfinite(elapsed) or elapsed < 0:
      raise RuntimeError(f"invalid elapsed time for history pass {i}")
    prefix = request + (b" true " if i else b" false ")
    if not response.startswith(prefix) or not response.endswith(b"\n"):
      raise RuntimeError(f"history pass {i} missing, stale or wrong cache state")
    settings, messages = json.loads(response[len(prefix) :])
    if settings != [["faux", "faux-1"], "off", None] or messages != expected:
      raise RuntimeError(f"history pass {i} returned a different context")
    times.append(elapsed)
  if reader.readline():
    raise RuntimeError("unexpected extra history output")
  return {"history_ms": times[0], "cached_history_ms": median(times[1:])}


def measure(home: ram_map.Home) -> dict[str, float]:
  path = Path(home.path) / "history.jsonl"
  sentinel = f"Audit {workload(home).randbytes(8).hex()} complete."
  expected, final_request = _transcript(path, sentinel)
  with subprocess.Popen(
    [Path(home.eukhe).with_name("session_open_bench"), "--observed", path],
    cwd=home.cwd,
    env=home.env,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
  ) as proc:
    metrics = _passes(proc.stdout, proc.stdin, expected)
    if proc.wait():
      raise RuntimeError(f"history reader exited {proc.returncode}")

  def run(binary: str, *args: str) -> bytes:
    command = [Path(home.eukhe).with_name(binary), path, *args]
    proc = subprocess.run(command, cwd=home.cwd, env=home.env, capture_output=True)
    if proc.returncode:
      raise RuntimeError(
        f"{binary} exited {proc.returncode}: {proc.stderr.decode(errors='replace')}"
      )
    return proc.stdout

  start = time.perf_counter()
  frame = run("eukhe-tui-replay", "--frame", "120x40")
  replay = run("eukhe-tui-replay", "--frame", "120x40")
  render_ms = (time.perf_counter() - start) * 1000 / 2
  if (
    final_request.encode() not in frame
    or sentinel.encode() not in frame
    or frame != replay
  ):
    raise RuntimeError(
      "History replay missed the final answer or produced inconsistent frames"
    )
  metrics["render_ms"] = render_ms
  return metrics
