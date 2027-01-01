import io
import json
import sys
import unittest
from contextlib import redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.research.turn_failures import main, measure


def event(number, conversation=1, kind="pi.assistant", **fields):
  return json.dumps(
    {"id": number, "conversationId": conversation, "kind": kind, **fields}
  ).encode()


def reply(number, stop, error=None, conversation=1, task=3):
  message = {"role": "assistant", "stopReason": stop}
  if error is not None:
    message["errorMessage"] = error
  return event(number, conversation, byTaskId=task, model=[message])


class TurnFailuresTests(unittest.TestCase):
  def test_interleaved_retries_count_attempts_but_credit_only_last_failure(self):
    metrics = measure(
      [
        reply(1, "error", "Your input exceeds the context window of this model."),
        reply(2, "error", "429: concurrency_limit", conversation=2),
        event(3, kind="pi.compaction"),
        reply(4, "error", "context_length_exceeded"),
        reply(5, "toolUse"),
        event(6, kind="pi.tool-result"),
        reply(7, "stop"),
        reply(8, "stop"),
      ]
    )
    self.assertEqual(metrics["assistant_attempts"], 6)
    self.assertEqual(metrics["context_overflows"], 2)
    self.assertEqual(metrics["context_overflow_recoveries"], 1)
    self.assertEqual(metrics["concurrency_limit_rejections"], 1)
    self.assertEqual(metrics["concurrency_limit_recoveries"], 0)

  def test_unrelated_or_incomplete_turn_does_not_recover(self):
    for interruption in (
      event(2, kind="pi.user"),
      event(2, kind="pi.reset"),
      event(2, kind="pi.drop"),
      reply(2, "aborted"),
      reply(2, "length"),
      reply(2, "error", "rate limit"),
      reply(2, "stop", task=4),
    ):
      with self.subTest(interruption=interruption):
        metrics = measure(
          [
            reply(1, "error", "Prompt is too long"),
            interruption,
            reply(3, "stop"),
          ]
        )
        self.assertEqual(metrics["context_overflow_recoveries"], 0)

  def test_only_assistant_errors_count_and_no_input_is_echoed(self):
    output = io.StringIO()
    with redirect_stdout(output):
      main(
        [
          event(
            1, kind="pi.user", model=[{"role": "user", "content": "concurrency_limit"}]
          ),
          reply(2, "error", "not_concurrency_limit"),
          reply(3, "error", '429 {"code":"concurrency_limit"} token=secret'),
          reply(4, "stop"),
          reply(5, "length", "context_length_exceeded"),
        ]
      )
    self.assertEqual(
      output.getvalue(),
      "METRIC assistant_attempts=4\n"
      "METRIC context_overflows=0\n"
      "METRIC context_overflow_recoveries=0\n"
      "METRIC concurrency_limit_rejections=1\n"
      "METRIC concurrency_limit_recoveries=1\n",
    )

  def test_invalid_or_replayed_input_fails_without_partial_metrics_or_payload(self):
    for invalid in (b"secret", b"\xff", b"{}", event(2, True), reply(1, "stop")):
      output = io.StringIO()
      with self.subTest(invalid=invalid), redirect_stdout(output):
        with self.assertRaisesRegex(
          SystemExit, "^invalid or unordered eukhe event at line 2$"
        ):
          main([reply(1, "error", "concurrency_limit"), invalid])
        self.assertEqual(output.getvalue(), "")


if __name__ == "__main__":
  _ = unittest.main()
