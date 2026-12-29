from __future__ import annotations

import asyncio
import importlib
import unittest
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest.mock import AsyncMock, patch


rlm_module = importlib.import_module("rlm")
bash_module = importlib.import_module("rlm.bash")
jobs_module = importlib.import_module("rlm.jobs")
repl_module = importlib.import_module("rlm.repl")


def _settled(job_id: str = "shell-1") -> dict[str, object]:
  return {
    "id": job_id,
    "kind": "shell",
    "state": "ok",
    "elapsed_ms": 45_000,
    "output": "BUILD-OK\n",
  }


def _host(replies: dict[str, Any]) -> AsyncMock:
  """A host that answers each request type with its reply."""

  async def answer(request_type: str, payload: dict[str, Any] | None = None) -> Any:
    return replies[request_type]

  return AsyncMock(side_effect=answer)


def _child(child_id: str) -> Any:
  return rlm_module.RLMSpawnHandle(
    rlm_child_id=child_id,
    name=child_id,
    session_dir=Path("/tmp") / child_id,
    model="faux-1",
  )


class JobsApiTest(unittest.TestCase):
  def setUp(self) -> None:
    handles = patch.dict(bash_module._activity_handles, clear=True)
    handles.start()
    self.addCleanup(handles.stop)

  def test_lists_the_session_jobs_and_the_subagents(self) -> None:
    running = {"id": "cell-1", "kind": "cell", "state": "running", "elapsed_ms": 1200}
    child = {
      "rlm_child_id": "child-1",
      "session_name": "worker",
      "session_dir": "/tmp/worker",
      "status": "running",
    }
    host_request = _host(
      {
        "jobs.list": {"jobs": [_settled(), running]},
        "rlm.list_subagents": {"subagents": [child]},
      }
    )

    with patch.object(rlm_module, "host_request", host_request):
      listed = asyncio.run(rlm_module.jobs.list())

    self.assertEqual(
      [(job.id, job.kind, job.state) for job in listed],
      [
        ("shell-1", "shell", "ok"),
        ("cell-1", "cell", "running"),
        ("child-1", "child", "running"),
      ],
    )
    self.assertEqual(listed[0].output, "BUILD-OK\n")
    self.assertIsNone(listed[1].output)

  def test_lists_a_cancelled_subagent_as_an_aborted_job(self) -> None:
    child = {
      "rlm_child_id": "child-1",
      "session_name": "worker",
      "session_dir": "/tmp/worker",
      "status": "cancelled",
      "duration_ms": 2400,
    }
    host_request = _host(
      {"jobs.list": {"jobs": []}, "rlm.list_subagents": {"subagents": [child]}}
    )

    with patch.object(rlm_module, "host_request", host_request):
      listed = asyncio.run(rlm_module.jobs.list())

    self.assertEqual(listed, [rlm_module.Job("child-1", "child", "aborted", 2400)])
    self.assertTrue(listed[0].settled)

  def test_cancel_of_a_running_subagent_returns_it_aborted(self) -> None:
    deleted = {
      "rlm_child_id": "child-1",
      "session_name": "worker",
      "session_dir": "/tmp/worker",
      "status": "cancelled",
      "duration_ms": 2400,
    }
    host_request = _host(
      {"rlm.delete_subagent": {"subagent": deleted, "outcome": "deleted"}}
    )
    handle = rlm_module.RLMSpawnHandle(
      rlm_child_id="child-1",
      name="worker",
      session_dir=Path("/tmp/worker"),
      model="stub/stub-1",
    )

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(rlm_module.jobs.cancel(handle))

    host_request.assert_awaited_once_with("rlm.delete_subagent", {"target": "child-1"})
    self.assertEqual(job, rlm_module.Job("child-1", "child", "aborted", 2400))

  def test_wait_on_all_work_returns_the_first_settled_job(self) -> None:
    host_request = _host({"jobs.wait": {"end": "job", "job": _settled()}})

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(rlm_module.jobs.wait())

    request_type, payload = host_request.await_args.args
    self.assertEqual(request_type, "jobs.wait")
    self.assertEqual(
      {key: value for key, value in payload.items() if key != "wait_id"},
      {"targets": None, "local": [], "timeout_s": None},
    )
    self.assertEqual(
      job, rlm_module.Job("shell-1", "shell", "ok", 45_000, "BUILD-OK\n")
    )

  def test_wait_names_its_targets_and_rounds_the_timeout_up(self) -> None:
    host_request = _host({"jobs.wait": {"end": "timeout"}})

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(
        rlm_module.jobs.wait(
          ["cell-1", rlm_module.Job("shell-2", "shell", "running", 0)], timeout_s=1.5
        )
      )

    payload = host_request.await_args.args[1]
    self.assertEqual(
      (payload["targets"], payload["timeout_s"]), (["cell-1", "shell-2"], 2)
    )
    self.assertIsNone(job)

  def test_a_queued_message_ends_the_wait(self) -> None:
    host_request = _host({"jobs.wait": {"end": "message"}})

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(rlm_module.jobs.wait())

    self.assertEqual(
      (job.kind, job.output),
      (
        "message",
        "A message arrived and ended this wait; it follows this result. Answer or act on it"
        " before waiting again: the jobs keep running and their results arrive on their own.",
      ),
    )

  def test_a_deferred_follow_up_does_not_promise_an_immediate_message(self) -> None:
    output = "A user follow-up is queued for after this turn."
    host_request = _host(
      {
        "jobs.wait": {"end": "message", "output": output},
        "rlm.collect": {"end": "message", "output": output},
      }
    )
    with patch.object(rlm_module, "host_request", host_request):
      named = asyncio.run(rlm_module.jobs.wait("cell-1"))
      child = asyncio.run(rlm_module.jobs.wait(_child("child-1")))
    self.assertEqual(named.output, output)
    self.assertEqual(child.output, output)

  def test_a_queued_message_ends_a_wait_on_a_subagent(self) -> None:
    running = {"rlm_child_id": "child-1", "status": "running", "settled": False}
    host_request = _host(
      {"rlm.collect": {"results": [running], "arrived": [], "end": "message"}}
    )

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(rlm_module.jobs.wait(_child("child-1")))

    self.assertEqual(
      host_request.await_args.args,
      ("rlm.collect", {"targets": ["child-1"], "timeout_ms": 2**53}),
    )
    self.assertEqual(
      job,
      rlm_module.Job(
        "message",
        "message",
        "ok",
        0,
        "A message arrived and ended this wait; it follows this result. Answer or act on it"
        " before waiting again: the jobs keep running and their results arrive on their own.",
      ),
    )

  def test_a_wait_on_subagents_returns_the_child_whose_result_arrived(self) -> None:
    read = {
      "rlm_child_id": "child-1",
      "status": "done",
      "settled": True,
      "answer_preview": "old",
    }
    fresh = {
      "rlm_child_id": "child-2",
      "status": "error",
      "settled": True,
      "error": "boom",
      "duration_ms": 900,
    }
    host_request = _host(
      {"rlm.collect": {"results": [read, fresh], "arrived": ["child-2"]}}
    )

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(
        rlm_module.jobs.wait([_child("child-1"), _child("child-2")], timeout_s=5)
      )

    self.assertEqual(host_request.await_args.args[1]["timeout_ms"], 5000)
    self.assertEqual(job, rlm_module.Job("child-2", "child", "error", 900, "boom"))

  def test_wait_classifies_each_target_once(self) -> None:
    host_request = _host(
      {"rlm.collect": {"results": [], "arrived": [], "end": "timeout"}}
    )
    with (
      patch.object(jobs_module, "_is_child", wraps=jobs_module._is_child) as is_child,
      patch.object(rlm_module, "host_request", host_request),
    ):
      job = asyncio.run(rlm_module.jobs.wait([_child("child-1")], timeout_s=1))
    self.assertIsNone(job)
    self.assertEqual(is_child.call_count, 1)

  def test_wait_rejects_mixed_child_and_job_targets(self) -> None:
    with self.assertRaises(TypeError):
      asyncio.run(rlm_module.jobs.wait([_child("child-1"), "cell-1"]))

  def test_cancel_returns_the_settled_job(self) -> None:
    killed = {
      "id": "cell-1",
      "kind": "cell",
      "state": "killed",
      "elapsed_ms": 3000,
      "output": "",
    }
    host_request = _host({"jobs.cancel": killed})

    with patch.object(rlm_module, "host_request", host_request):
      job = asyncio.run(rlm_module.jobs.cancel("cell-1"))

    host_request.assert_awaited_once_with("jobs.cancel", {"job": "cell-1"})
    self.assertEqual(job.state, "killed")

  def test_wait_frame_precedes_one_shot_completion_even_during_the_snapshot(
    self,
  ) -> None:
    for already_ready in (False, True):
      with self.subTest(already_ready=already_ready):
        frames: list[dict[str, Any]] = []
        consumed: list[bool] = []
        pending: dict[str, asyncio.Future[Any]] = {}

        class Settling:
          first_snapshot = True

          def is_set(self) -> bool:
            ready = already_ready or not self.first_snapshot
            self.first_snapshot = False
            return ready

        handle = SimpleNamespace(
          _done=Settling(),
          _wait=AsyncMock(return_value=None),
          _note_result_consumed=lambda: consumed.append(True),
          _pid=42,
          _result=SimpleNamespace(exit_code=0, duration=0.01, output="done"),
        )

        async def scenario() -> Any:
          loop = asyncio.get_running_loop()
          wait_request: str | None = None

          def send(frame: dict[str, Any]) -> None:
            nonlocal wait_request
            frames.append(frame)
            data = frame["data"]
            if data["type"] == "jobs.wait":
              wait_request = frame["id"]
              if already_ready:
                pending[frame["id"]].set_result(
                  {"status": "ok", "result": {"end": "local", "index": 0}}
                )
            elif data["type"] == "jobs.wait_event":
              assert wait_request is not None, "completion overtook registration"
              self.assertEqual(data["wait_id"], frames[0]["data"]["wait_id"])
              pending[wait_request].set_result(
                {"status": "ok", "result": {"end": "local", "index": 0}}
              )

          with (
            patch.object(repl_module, "_loop", loop),
            patch.object(repl_module, "_host_closed", False),
            patch.object(repl_module, "_protocol_fd", 1),
            patch.object(repl_module, "_pending_host", pending),
            patch.object(repl_module, "_send", send),
          ):
            return await asyncio.wait_for(jobs_module._wait([handle], [], 60), 1)

        job = asyncio.run(scenario())
        self.assertEqual(job, rlm_module.Job("bash-42", "bash", "ok", 10, "done"))
        self.assertEqual(consumed, [True])
        self.assertEqual(
          [frame["data"]["type"] for frame in frames],
          ["jobs.wait"] if already_ready else ["jobs.wait", "jobs.wait_event"],
        )
        self.assertEqual(pending, {})

  def test_wait_frame_precedes_early_cancellation_and_removes_the_pending_reply(
    self,
  ) -> None:
    frames: list[dict[str, Any]] = []
    pending: dict[str, asyncio.Future[Any]] = {}

    async def scenario() -> None:
      loop = asyncio.get_running_loop()
      with (
        patch.object(repl_module, "_loop", loop),
        patch.object(repl_module, "_host_closed", False),
        patch.object(repl_module, "_protocol_fd", 1),
        patch.object(repl_module, "_pending_host", pending),
        patch.object(repl_module, "_send", frames.append),
      ):
        waiting = asyncio.create_task(jobs_module._wait([], ["cell-1"], 60))
        loop.call_soon(waiting.cancel)
        with self.assertRaises(asyncio.CancelledError):
          await asyncio.wait_for(waiting, 1)

    asyncio.run(scenario())
    self.assertEqual(
      [frame["data"]["type"] for frame in frames], ["jobs.wait", "jobs.wait_event"]
    )
    self.assertTrue(frames[1]["data"]["cancel"])
    self.assertEqual(frames[0]["data"]["wait_id"], frames[1]["data"]["wait_id"])
    self.assertEqual(pending, {})

  def test_a_wait_ends_at_the_local_cap_when_the_host_stays_silent(self) -> None:
    cancelled = asyncio.Event()
    events: list[dict[str, Any]] = []

    async def stuck(request_type: str, payload: dict[str, Any] | None = None) -> Any:
      assert request_type == "jobs.wait"
      try:
        await asyncio.Event().wait()
      except asyncio.CancelledError:
        cancelled.set()
        raise

    host_request = AsyncMock(side_effect=stuck)

    async def scenario() -> bool | None:
      with (
        patch.object(rlm_module, "host_request", host_request),
        patch.object(jobs_module, "_send_wait_event", events.append),
        patch.object(jobs_module, "_local_timeout_s", return_value=0.0),
      ):
        waited = await rlm_module.jobs.wait("cell-1", timeout_s=1)
      await asyncio.sleep(0)
      return waited

    self.assertIsNone(asyncio.run(scenario()))
    self.assertTrue(cancelled.is_set())
    self.assertEqual([event.get("cancel") for event in events], [True])
    self.assertEqual(
      (
        jobs_module._local_timeout_s(None),
        jobs_module._local_timeout_s(60),
        jobs_module._local_timeout_s(7200),
      ),
      (1800, 60, 1800),
    )

  def test_rejects_bad_arguments_and_bad_replies(self) -> None:
    host_request = _host({"jobs.wait": {"end": "lost"}})
    with patch.object(rlm_module, "host_request", host_request):
      with self.assertRaises(TypeError):
        asyncio.run(rlm_module.jobs.wait("cell-1", timeout_s=-1))
      with self.assertRaises(ValueError):
        asyncio.run(rlm_module.jobs.wait([]))
      with self.assertRaises(TypeError):
        asyncio.run(rlm_module.jobs.cancel(""))
      with self.assertRaises(RuntimeError):
        asyncio.run(rlm_module.jobs.wait("cell-1"))


if __name__ == "__main__":
  unittest.main()
