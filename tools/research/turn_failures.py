import json
import re
import sys
from collections.abc import Iterable

CONCURRENCY = re.compile(r"\bconcurrency_limit\b", re.I)
OVERFLOW = re.compile(
  r"\b(?:context_length_exceeded|model_context_window_exceeded|context length exceeded"
  r"|context window exceeded|exceeds the context window"
  r"|maximum context length is [\d,]+ tokens"
  r"|prompt (?:is )?too long)\b",
  re.I,
)


def identifier(value: object) -> int:
  if type(value) is not int or not 0 <= value < 2**64:
    raise ValueError("invalid identifier")
  return value


def measure(lines: Iterable[bytes]) -> dict[str, int]:
  metrics = {
    "assistant_attempts": 0,
    "context_overflows": 0,
    "context_overflow_recoveries": 0,
    "concurrency_limit_rejections": 0,
    "concurrency_limit_recoveries": 0,
  }
  last: dict[int, int] = {}
  pending: dict[int, tuple[int | None, str]] = {}
  for number, line in enumerate(lines, 1):
    try:
      entry = json.loads(line)
      conversation = identifier(entry["conversationId"])
      current = identifier(entry["id"])
      if current <= last.get(conversation, -1):
        raise ValueError("unordered entries")
      last[conversation] = current
      kind = entry["kind"]
      if not isinstance(kind, str):
        raise ValueError("invalid entry kind")
      if kind in ("pi.user", "pi.reset", "pi.drop"):
        pending.pop(conversation, None)
      if kind != "pi.assistant":
        continue
      (message,) = entry["model"]
      if message["role"] != "assistant":
        raise ValueError("expected assistant")
      task = identifier(entry["byTaskId"]) if "byTaskId" in entry else None
      stop = message["stopReason"]
      error = message.get("errorMessage", "")
      metrics["assistant_attempts"] += 1
      previous = pending.pop(conversation, None)
      if stop == "error":
        if CONCURRENCY.search(error):
          metrics["concurrency_limit_rejections"] += 1
          pending[conversation] = (task, "concurrency_limit_recoveries")
        elif OVERFLOW.search(error):
          metrics["context_overflows"] += 1
          pending[conversation] = (task, "context_overflow_recoveries")
      elif previous and previous[0] == task and not error:
        if stop == "stop":
          metrics[previous[1]] += 1
        elif stop == "toolUse":
          pending[conversation] = previous
    except (ValueError, KeyError, TypeError, RecursionError):
      raise ValueError(f"invalid or unordered eukhe event at line {number}") from None
  if not last:
    raise ValueError("no eukhe events")
  return metrics


def main(lines: Iterable[bytes]) -> None:
  try:
    metrics = measure(lines)
  except ValueError as error:
    raise SystemExit(str(error)) from None
  for name, value in metrics.items():
    print(f"METRIC {name}={value}")


if __name__ == "__main__":
  main(sys.stdin.buffer)
