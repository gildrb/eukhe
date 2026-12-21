from __future__ import annotations

import asyncio
import importlib
import json
import sys
import threading
import unittest
from types import SimpleNamespace
from typing import Any
from unittest import mock

import rlm.repl as repl

bash_module = sys.modules["rlm.bash"]


def lane_requests() -> list[dict[str, Any]]:
  return [
    {"type": "mcp_status", "id": "status", "servers": ["test"]},
    {"type": "mcp_call", "id": "tool", "server": "test", "tool": "echo"},
    {"type": "mcp_resource", "id": "resource", "server": "test"},
    {"type": "call", "id": "remote", "module": "test", "function": "echo"},
  ]


def legacy_cap(rows, fields):
  rows = list(rows)
  for wrapper in ({}, fields):
    while len(json.dumps({**wrapper, "activities": rows})) > 16_384 and len(rows) > 1:
      victim = next(
        (index for index, row in enumerate(rows) if row["status"] != "running"),
        0,
      )
      rows.pop(victim)
  return rows


def activity_rows(count):
  return [
    {
      "id": str(index),
      "command": ('nul\0 newline\n quote" slash\\ snow雪 plane😀' * (1 + index % 8))[
        :512
      ],
      "pid": index,
      "startedAt": "2026-01-01T00:00:00+00:00",
      "durationMs": index,
      "status": "finished" if index % 3 == 1 else "running",
      "exitCode": 0 if index % 3 == 1 else None,
      "outputBytes": index * 100,
    }
    for index in range(count)
  ]


class ActivityBudgetTest(unittest.TestCase):
  def test_mixed_escaped_rows_match_both_legacy_caps(self):
    fields = {"event": "done", "id": "\0😀" * 128, "status": "ok"}
    for count in (0, 1, 16, 64, 128):
      for status in (None, "running", "finished"):
        with self.subTest(count=count, status=status):
          rows = activity_rows(count)
          if status is not None:
            rows = [{**row, "status": status} for row in rows]
          original = [row.copy() for row in rows]
          expected = legacy_cap(rows, fields)
          actual = bash_module._cap_activity_rows(rows, fields)
          self.assertEqual(actual, expected)
          self.assertEqual(rows, original)
          self.assertLessEqual(
            len(json.dumps({**fields, "activities": actual})), 16_384
          )

  def test_encoded_row_visits_are_linear_including_final_frame(self):
    original_dumps = json.dumps
    for count in (128, 256, 512):
      with self.subTest(count=count):
        rows = activity_rows(count)
        handles = {
          row["id"]: SimpleNamespace(
            command=row["command"],
            _pid=row["pid"],
            _started_at=row["startedAt"],
            _started=0,
            _result=SimpleNamespace(duration=1, exit_code=0),
            _reaped=row["status"] == "finished",
            _callback_lock=threading.Lock(),
            _buffer=SimpleNamespace(written=lambda: 10),
          )
          for row in rows
        }
        encoded_visits = 0
        frames = []

        def counted_dumps(value, *args, **kwargs):
          nonlocal encoded_visits
          if isinstance(value, dict) and "command" in value:
            encoded_visits += 1
          elif isinstance(value, dict):
            encoded_visits += len(value.get("activities", []))
          return original_dumps(value, *args, **kwargs)

        def write_frame(fd, data):
          frames.append(bytes(data))
          return len(data)

        with (
          mock.patch.object(bash_module, "_activity_handles", handles),
          mock.patch.object(json, "dumps", counted_dumps),
          mock.patch.object(repl.os, "write", side_effect=write_frame),
        ):
          repl._handle_bash_activity({"id": "\0😀" * 128, "action": "list"})
        self.assertEqual(len(frames), 1)
        frame = json.loads(frames[0])
        self.assertEqual(encoded_visits, count + len(frame["activities"]))
        self.assertLessEqual(len(frames[0]), 16_384)
        ids = [int(row["id"]) for row in frame["activities"]]
        self.assertEqual(ids, sorted(ids))


class ActivityWorkerShutdownTest(unittest.TestCase):
  def test_shutdown_discards_queued_kill_and_bounds_pending_activity(self):
    entered = threading.Event()
    release = threading.Event()
    actions = []
    sent = []

    def handle(req):
      actions.append(req["action"])
      entered.set()
      if not release.wait(2):
        raise AssertionError("activity worker was not released")

    with (
      mock.patch.object(repl, "_handle_bash_activity", handle),
      mock.patch.object(repl, "_send", sent.append),
    ):
      worker = repl._BashActivityWorker()
      try:
        worker.submit({"id": "list", "action": "list"})
        self.assertTrue(entered.wait(1))
        for index in range(worker._requests.maxsize):
          worker.submit({"id": str(index), "action": "kill"})
        worker.submit({"id": "overflow", "action": "kill"})
        self.assertEqual(
          sent,
          [
            {
              "event": "done",
              "id": "overflow",
              "status": "error",
              "reason": "bash activity queue is full",
            }
          ],
        )
        worker.close()
      finally:
        worker.close()
        release.set()
        worker._thread.join(1)
      self.assertEqual(actions, ["list"])
      self.assertFalse(worker._thread.is_alive())


class ControlProgressTest(unittest.IsolatedAsyncioTestCase):
  async def test_gated_activity_does_not_hold_interrupt_or_host_reply(self):
    loop = asyncio.get_running_loop()
    queue = asyncio.Queue()
    entered = threading.Event()
    release = threading.Event()
    reader_done = asyncio.Event()
    activity_done = asyncio.Event()
    reply = loop.create_future()
    observed = []
    failures = []

    def activity(*args, **kwargs):
      entered.set()
      if not release.wait(2):
        raise AssertionError("activity worker was not released")
      return {"activities": []}

    def send(frame):
      observed.append(("activity", frame))
      loop.call_soon_threadsafe(activity_done.set)

    def read():
      try:
        repl._handle_request_line(
          b'{"type":"bash_activity","id":"activity","action":"list"}', queue, {}
        )
        if not entered.wait(1):
          raise AssertionError("activity worker did not start")
        repl._handle_request_line(b'{"type":"interrupt","id":"cell"}', queue, {})
        repl._handle_request_line(
          b'{"type":"host_reply","id":"reply","data":{"status":"ok","result":7}}',
          queue,
          {},
        )
      except BaseException as exc:
        failures.append(exc)
      finally:
        loop.call_soon_threadsafe(reader_done.set)

    with (
      mock.patch.object(repl, "_loop", loop),
      mock.patch.object(repl, "_pending_host", {"reply": reply}),
      mock.patch.object(
        repl,
        "_request_interrupt",
        side_effect=lambda rid: observed.append(("interrupt", rid)),
      ),
      mock.patch.object(repl, "_send", send),
      mock.patch.object(bash_module, "activity_request", activity),
    ):
      worker = repl._BashActivityWorker()
      with mock.patch.object(repl, "_bash_activity_worker", worker):
        reader = threading.Thread(target=read)
        reader.start()
        try:
          await asyncio.wait_for(reader_done.wait(), 1)
          self.assertFalse(failures, failures)
          self.assertEqual(
            await asyncio.wait_for(reply, 1), {"status": "ok", "result": 7}
          )
          self.assertEqual(observed, [("interrupt", "cell")])
          release.set()
          await asyncio.wait_for(activity_done.wait(), 1)
          self.assertEqual(observed[1][1]["id"], "activity")
        finally:
          release.set()
          worker.close()
          reader.join(1)
          worker._thread.join(1)
        self.assertFalse(reader.is_alive())
        self.assertFalse(worker._thread.is_alive())

  async def test_all_lanes_reply_during_execute_await_and_state_stays_fifo(self):
    import rlm.mcp as mcp_mod

    remote_mod = importlib.import_module("rlm.remote")

    loop = asyncio.get_running_loop()
    queue = asyncio.Queue()
    entered = asyncio.Event()
    release = asyncio.Event()
    lanes_done = asyncio.Event()
    state_done = asyncio.Event()
    order = []
    sent = []
    remaining = {req["id"] for req in lane_requests()}

    async def execute(req, ns):
      order.append("execute start")
      entered.set()
      await release.wait()
      order.append("execute end")

    async def state(req, ns):
      order.append(req["type"])
      state_done.set()

    async def result(*args):
      return {"ok": True}

    def send(frame):
      sent.append(frame)
      if frame.get("event") == "done":
        remaining.discard(frame["id"])
        if not remaining:
          lanes_done.set()

    def submit(req):
      repl._handle_request_line(json.dumps(req).encode(), queue, {})

    with (
      mock.patch.object(repl, "_loop", loop),
      mock.patch.object(repl, "_host_closed", False),
      mock.patch.object(repl, "_fail_sync_host_requests"),
      mock.patch.object(repl, "_inflight", set()),
      mock.patch.object(repl, "_mcp_status_tasks", set()),
      mock.patch.object(repl, "_bash_activity_worker", None),
      mock.patch.object(repl, "_send", send),
      mock.patch.object(repl, "_handle_execute", execute),
      mock.patch.object(repl, "_handle_state", state),
      mock.patch.object(repl, "_kill_live_handles"),
      mock.patch.object(repl.signal, "signal"),
      mock.patch.object(mcp_mod, "status", result),
      mock.patch.object(mcp_mod, "call_tool", result),
      mock.patch.object(mcp_mod, "list_resources", result),
      mock.patch.object(mcp_mod, "close", result),
      mock.patch.object(remote_mod, "lookup", return_value=result),
    ):
      serving = asyncio.create_task(repl._serve(queue, {}))
      try:
        submit({"type": "execute", "id": "cell", "code": "await gate"})
        await asyncio.wait_for(entered.wait(), 1)
        submit(
          {
            "type": "snapshot",
            "id": "snapshot",
            "path": "unused",
            "manifest_path": "unused",
          }
        )
        submit({"type": "restore", "id": "restore", "path": "unused"})
        for req in lane_requests():
          submit(req)
        await asyncio.wait_for(lanes_done.wait(), 1)
        self.assertEqual(order, ["execute start"])
        self.assertEqual(
          {frame["id"] for frame in sent if frame.get("status") == "ok"},
          {"status", "tool", "resource", "remote"},
        )
        release.set()
        await asyncio.wait_for(state_done.wait(), 1)
        submit({"type": "shutdown", "id": "shutdown"})
        await asyncio.wait_for(serving, 1)
        self.assertEqual(order, ["execute start", "execute end", "snapshot", "restore"])
      finally:
        release.set()
        serving.cancel()
        await asyncio.gather(serving, return_exceptions=True)

  async def test_expired_lanes_never_invoke_side_effects(self):
    import rlm.mcp as mcp_mod

    remote_mod = importlib.import_module("rlm.remote")

    loop = asyncio.get_running_loop()
    queue = asyncio.Queue()
    clock = [0.0]
    sent = []
    done = asyncio.Event()
    calls = []

    async def side_effect(*args):
      calls.append(args)
      return {}

    def send(frame):
      sent.append(frame)
      if sum(frame.get("event") == "done" for frame in sent) == 4:
        done.set()

    with (
      mock.patch.object(repl, "_loop", loop),
      mock.patch.object(repl, "_host_closed", False),
      mock.patch.object(repl, "_mcp_status_tasks", set()),
      mock.patch.object(repl, "time", SimpleNamespace(monotonic=lambda: clock[0])),
      mock.patch.object(repl, "_send", send),
      mock.patch.object(mcp_mod, "status", side_effect),
      mock.patch.object(mcp_mod, "call_tool", side_effect),
      mock.patch.object(mcp_mod, "list_resources", side_effect),
      mock.patch.object(
        remote_mod, "lookup", return_value=lambda: calls.append("remote")
      ),
    ):
      for req in lane_requests():
        repl._handle_request_line(
          json.dumps({**req, "timeout_ms": 10}).encode(), queue, {}
        )
      clock[0] = 1.0
      await asyncio.wait_for(done.wait(), 1)
      await asyncio.gather(*repl._mcp_status_tasks)
    self.assertEqual(calls, [])
    dones = {frame["id"]: frame for frame in sent if frame.get("event") == "done"}
    self.assertTrue(all(frame["status"] == "error" for frame in dones.values()))
    self.assertEqual(dones["remote"]["reason"], "timeout")
    self.assertEqual(dones["remote"]["error"], "echo did not finish within 10 ms")

  async def test_shutdown_cancels_admitted_lane_before_close_and_rejects_late_lane(
    self,
  ):
    import rlm.mcp as mcp_mod

    loop = asyncio.get_running_loop()
    queue = asyncio.Queue()
    entered = asyncio.Event()
    order = []

    async def status(servers, timeout_ms):
      order.append("start")
      entered.set()
      try:
        await asyncio.Event().wait()
      finally:
        order.append("cancel")

    async def close():
      order.append("close")

    with (
      mock.patch.object(repl, "_loop", loop),
      mock.patch.object(repl, "_host_closed", False),
      mock.patch.object(repl, "_fail_sync_host_requests"),
      mock.patch.object(repl, "_mcp_status_tasks", set()),
      mock.patch.object(repl, "_bash_activity_worker", None),
      mock.patch.object(repl, "_send"),
      mock.patch.object(repl, "_kill_live_handles"),
      mock.patch.object(repl.signal, "signal"),
      mock.patch.object(mcp_mod, "status", status),
      mock.patch.object(mcp_mod, "close", close),
    ):
      serving = asyncio.create_task(repl._serve(queue, {}))
      try:
        repl._handle_request_line(json.dumps(lane_requests()[0]).encode(), queue, {})
        await asyncio.wait_for(entered.wait(), 1)
        repl._handle_request_line(b'{"type":"shutdown","id":"shutdown"}', queue, {})
        repl._handle_request_line(
          b'{"type":"mcp_status","id":"late","servers":["test"]}', queue, {}
        )
        await asyncio.wait_for(serving, 1)
        self.assertEqual(order, ["start", "cancel", "close"])
        self.assertEqual(repl._mcp_status_tasks, set())
      finally:
        serving.cancel()
        await asyncio.gather(serving, return_exceptions=True)

  async def test_shutdown_between_lane_spawn_and_start_prevents_side_effect(self):
    import rlm.mcp as mcp_mod

    loop = asyncio.get_running_loop()
    queue = asyncio.Queue()
    calls = []

    async def status(*args):
      calls.append(args)
      return []

    with (
      mock.patch.object(repl, "_loop", loop),
      mock.patch.object(repl, "_host_closed", False),
      mock.patch.object(repl, "_fail_sync_host_requests"),
      mock.patch.object(repl, "_mcp_status_tasks", set()),
      mock.patch.object(repl, "_bash_activity_worker", None),
      mock.patch.object(repl, "_send"),
      mock.patch.object(mcp_mod, "status", status),
    ):
      repl._handle_request_line(json.dumps(lane_requests()[0]).encode(), queue, {})
      repl._handle_request_line(b'{"type":"shutdown","id":"shutdown"}', queue, {})
      barrier = loop.create_future()
      loop.call_soon(barrier.set_result, None)
      await barrier
      await asyncio.gather(*repl._mcp_status_tasks)
    self.assertEqual(calls, [])


if __name__ == "__main__":
  unittest.main()
