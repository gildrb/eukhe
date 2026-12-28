"""Async-by-default shell execution: bash() spawns immediately and returns a live handle."""

from __future__ import annotations

import asyncio
import atexit
import fcntl
import functools
import json
import os
import secrets
import selectors
import shutil
import signal
import socket
import struct
import subprocess
import sys
import termios
import threading
import time
from collections import deque
from collections.abc import Callable, Generator
from dataclasses import dataclass
from datetime import datetime, timezone
from typing import Any, NoReturn

_HEAD_CAP = 512 * 1024
_TAIL_CAP = 3 * 512 * 1024
_READ_CHUNK = 65536
_STATUS_FD = 9
_OUTPUT_FD = 8
_COMPLETION_PREFIX = b"\x1eeukhe-complete:"
_COMPLETION_SUFFIX = b"\x1f"
_CANCEL_TERM_GRACE = 0.5
_CANCEL_KILL_WAIT = 2.0
_COMPLETION_NOTICE_COMMAND_CAP = 1000
_BASH_COMMAND_MIME = "application/vnd.eukhe.bash-command+json"
_ASYNCIO_WRAPPER_CALLBACKS = {
  ("asyncio.tasks", "gather.<locals>._done_callback"),
  ("asyncio.tasks", "shield.<locals>._inner_done_callback"),
  ("asyncio.tasks", "_wait.<locals>._on_completion"),
  ("asyncio.tasks", "as_completed.<locals>._on_completion"),
  ("asyncio.tasks", "_release_waiter"),
}

_live_handles: set["BashHandle"] = set()
_activity_handles: dict[str, "BashHandle"] = {}
_activity_order: deque[str] = deque()
_ACTIVITY_HISTORY_CAP = 64
_live_lock = threading.Lock()
_hook_installed = False
_hook_lock = threading.Lock()


def _current_cell_completion_context() -> (
  tuple[asyncio.Event, asyncio.Task[Any] | None] | None
):
  """Get the creating REPL cell's lifecycle without coupling standalone use to repl."""
  try:
    from . import repl

    if repl.is_active():
      return repl.current_cell_completion_context()
  except (ImportError, RuntimeError):
    pass
  return None


def _consume_notice_task(task: asyncio.Task[None]) -> None:
  """Retrieve detached notifier failures so they never become loop warnings."""
  if not task.cancelled():
    task.exception()


def _capped(command: str) -> str:
  if len(command) > _COMPLETION_NOTICE_COMMAND_CAP:
    return command[:_COMPLETION_NOTICE_COMMAND_CAP] + "\n... [command truncated]"
  return command


def _completion_reaches(
  start: asyncio.Future[Any], targets: tuple[asyncio.Future[Any], ...]
) -> bool:
  """Follow asyncio's wrapper and TaskGroup ownership callbacks."""
  pending = [start]
  seen_futures: set[int] = set()
  seen_values: set[int] = set()

  def collect(value: Any, depth: int = 0) -> None:
    if isinstance(value, asyncio.Future):
      pending.append(value)
      return
    identity = id(value)
    if depth >= 4 or identity in seen_values:
      return
    seen_values.add(identity)

    nested: list[Any] = []
    if isinstance(value, asyncio.Queue):
      pending.extend(value._getters)
    elif isinstance(value, functools.partial):
      nested.extend((value.func, value.args, value.keywords))
    elif isinstance(value, dict):
      nested.extend(value.keys())
      nested.extend(value.values())
    elif isinstance(value, (tuple, list, set, frozenset)):
      nested.extend(value)
    else:
      closure = getattr(value, "__closure__", None) or ()
      for cell in closure:
        try:
          nested.append(cell.cell_contents)
        except ValueError:
          pass
      bound_self = getattr(value, "__self__", None)
      if bound_self is not None:
        nested.append(bound_self)
    for item in nested:
      collect(item, depth + 1)

  while pending:
    future = pending.pop()
    if any(future is target for target in targets):
      return True
    if id(future) in seen_futures:
      continue
    seen_futures.add(id(future))
    for entry in getattr(future, "_callbacks", None) or ():
      callback = entry[0] if isinstance(entry, tuple) else entry
      base = callback.func if isinstance(callback, functools.partial) else callback
      identity = (
        getattr(base, "__module__", None),
        getattr(base, "__qualname__", None),
      )
      if identity in _ASYNCIO_WRAPPER_CALLBACKS:
        collect(callback)
      elif identity == ("asyncio.tasks", "_AsCompletedIterator._handle_completion"):
        collect(base.__self__._done)
      elif identity == (None, "Task.task_wakeup"):
        task = getattr(callback, "__self__", None)
        if isinstance(task, asyncio.Task):
          pending.append(task)
      elif identity == ("asyncio.taskgroups", "TaskGroup._on_task_done"):
        parent = getattr(getattr(callback, "__self__", None), "_parent_task", None)
        if isinstance(parent, asyncio.Future):
          pending.append(parent)
  return False


def _creating_cell_waits_for(
  owner: asyncio.Task[Any] | None, awaiter: asyncio.Task[Any] | None
) -> bool:
  """Return whether the cell owner directly or transitively waits for awaiter."""
  if owner is None or awaiter is None:
    return False
  if owner is awaiter:
    return True
  waiter = getattr(owner, "_fut_waiter", None)
  targets: tuple[asyncio.Future[Any], ...] = (owner,)
  if isinstance(waiter, asyncio.Future):
    targets += (waiter,)
  return _completion_reaches(awaiter, targets)


def _live_cell_owner() -> asyncio.Task[Any] | None:
  """Body task of the cell executing right now, ignoring detached context copies."""
  try:
    from . import repl

    if repl.is_active():
      return repl.active_cell_task()
  except (ImportError, RuntimeError):
    pass
  return None


@dataclass(frozen=True)
class BashResult:
  exit_code: int
  output: str
  duration: float


class _BoundedBuffer:
  """First _HEAD_CAP bytes plus a rolling _TAIL_CAP-byte tail; the middle is dropped."""

  def __init__(self) -> None:
    self._head = bytearray()
    self._tail: deque[bytes] = deque()
    self._tail_size = 0
    self._dropped = 0
    self._lock = threading.Lock()

  def write(self, chunk: bytes) -> None:
    with self._lock:
      if len(self._head) < _HEAD_CAP:
        take = _HEAD_CAP - len(self._head)
        self._head.extend(chunk[:take])
        chunk = chunk[take:]
      if not chunk:
        return
      self._tail.append(chunk)
      self._tail_size += len(chunk)
      while self._tail_size > _TAIL_CAP:
        excess = self._tail_size - _TAIL_CAP
        oldest = self._tail[0]
        if len(oldest) <= excess:
          self._tail.popleft()
          self._tail_size -= len(oldest)
          self._dropped += len(oldest)
        else:
          self._tail[0] = oldest[excess:]
          self._tail_size -= excess
          self._dropped += excess

  def size(self) -> int:
    with self._lock:
      return len(self._head) + self._tail_size

  def written(self) -> int:
    """Every byte written so far, dropped ones included: grows while output arrives."""
    with self._lock:
      return len(self._head) + self._tail_size + self._dropped

  def text(self) -> str:
    with self._lock:
      head = bytes(self._head)
      tail = b"".join(self._tail)
      dropped = self._dropped
    if not dropped:
      return (head + tail).decode("utf-8", errors="replace")
    marker = f"\n... [{dropped} bytes dropped] ...\n"
    return (
      head.decode("utf-8", errors="replace")
      + marker
      + tail.decode("utf-8", errors="replace")
    )


class BashHandle:
  """Live handle to a shell command; await it for the BashResult.

  A handle awaited before any other API use (the `await bash(cmd)` one-shot
  form, including `h = bash(cmd)` awaited immediately) owns the command:
  cancelling that await kills the process group. Touching .pid/.running/
  .output()/.tail()/.poll()/.kill() first marks the handle as a background
  handle; later awaits only wait and cancelling them leaves it running.
  """

  def __init__(self, command: str) -> None:
    self.command = command
    self._activity_id = secrets.token_hex(16)
    completion_context = _current_cell_completion_context()
    self._creating_cell_finished = completion_context[0] if completion_context else None
    self._creating_cell_task = completion_context[1] if completion_context else None
    self._awaited_by_creating_cell = False
    self._buffer = _BoundedBuffer()
    self._done = threading.Event()
    self._eof = threading.Event()
    self._completion_terminal = threading.Event()
    self._completion_output: str | None = None
    self._completion_lock = threading.Lock()
    self._completion_pending = b""
    self._status: int | None = None
    self._status_known = threading.Event()
    self._reaped = False
    self._result: BashResult | None = None
    self._callbacks: list[Callable[[], None]] = []
    self._reap_callback: Callable[[], None] | None = None
    self._result_consumed = False
    self._noticed = False
    self._stopped_by: str | None = None
    self._consumed_notice: Callable[[], None] | None = None
    self._callback_lock = threading.Lock()
    self._started = time.monotonic()
    self._started_at = datetime.now(timezone.utc).isoformat()
    self._status_read = -1
    self._wake_read = -1
    self._wake_write = -1
    self._pump_transfer = False
    parent_sock, child_sock = socket.socketpair()
    self._status_read = parent_sock.detach()
    status_write = child_sock.detach()
    try:
      self._wake_read, self._wake_write = os.pipe()
    except BaseException:
      os.close(self._status_read)
      os.close(status_write)
      raise
    completion_token = secrets.token_hex(32)
    token_midpoint = len(completion_token) // 2
    self._completion_marker = (
      _COMPLETION_PREFIX + completion_token.encode("ascii") + _COMPLETION_SUFFIX
    )
    script = _status_script(
      _with_prefix(command),
      completion_token[:token_midpoint],
      completion_token[token_midpoint:],
    )
    try:
      self._proc = subprocess.Popen(
        [_shell(), "-c", script],
        cwd=os.getcwd(),
        env=_child_env(),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        start_new_session=True,
        stdin=status_write,
      )
    except BaseException:
      for fd in (self._status_read, self._wake_read, self._wake_write):
        os.close(fd)
      raise
    finally:
      os.close(status_write)
    self._pid: int = self._proc.pid
    self._released = False
    journal = _journal_target()
    self._journal: _JournalTarget | None = (
      journal if isinstance(journal, _JournalTarget) else None
    )
    with _live_lock:
      _live_handles.add(self)
      _activity_handles[self._activity_id] = self
    enrolled = journal is None or (
      isinstance(journal, _JournalTarget)
      and _record_journal(self._pid, active=True, journal=journal)
    )
    if not enrolled:
      self._abort_spawn()
      raise RuntimeError(
        "bash(): orphan-journal enrollment failed (journal configured but the "
        "pid could not be recorded); the spawned process was killed"
      )
    try:
      os.write(self._status_read, b"\n")
    except OSError:
      pass
    threading.Thread(target=self._pump, daemon=True).start()
    threading.Thread(target=self._report, daemon=True).start()
    threading.Thread(target=self._watch, daemon=True).start()
    self._schedule_background_completion_notice()

  @property
  def pid(self) -> int:
    self._released = True
    return self._pid

  @property
  def running(self) -> bool:
    self._released = True
    return not self._reaped

  def output(self) -> str:
    self._released = True
    self._note_result_consumed()
    return self._buffer.text()

  def tail(self, n: int = 50) -> str:
    self._released = True
    self._note_result_consumed()
    return "\n".join(self._buffer.text().splitlines()[-n:])

  def poll(self) -> BashResult | None:
    self._released = True
    self._note_result_consumed()
    return self._result if self._done.is_set() else None

  def kill(self, sig: int = signal.SIGTERM, grace: float = 5.0) -> None:
    self._stop("agent", sig, grace)

  def _stop(self, stopper: str, sig: int = signal.SIGTERM, grace: float = 5.0) -> None:
    self._released = True
    if self._reaped:
      return
    with self._callback_lock:
      if self._stopped_by is None and not self._done.is_set():
        self._stopped_by = stopper
    _signal_group(self._pid, sig)
    if sig == signal.SIGTERM:
      timer = threading.Timer(grace, self._force_kill)
      timer.daemon = True
      timer.start()

  def _force_kill(self) -> None:
    if not self._reaped:
      _signal_group(self._pid, signal.SIGKILL)

  def _pump(self) -> None:
    stdout = self._proc.stdout
    assert stdout is not None
    fd = stdout.fileno()
    try:
      with selectors.DefaultSelector() as sel:
        sel.register(fd, selectors.EVENT_READ)
        while True:
          sel.select()
          self._pump_transfer = True
          try:
            chunk = os.read(fd, _READ_CHUNK)
            if not chunk:
              break
            self._consume_output(chunk)
          finally:
            self._pump_transfer = False
    except (OSError, ValueError):
      pass
    self._abandon_completion()
    try:
      stdout.close()
    except OSError:
      pass
    self._eof.set()

  def _consume_output(self, chunk: bytes) -> None:
    marker = self._completion_marker
    assert marker is not None
    with self._completion_lock:
      if self._completion_terminal.is_set():
        self._buffer.write(chunk)
        return
      data = self._completion_pending + chunk
      marker_at = data.find(marker)
      if marker_at >= 0:
        self._buffer.write(data[:marker_at])
        self._completion_pending = b""
        self._completion_output = self._buffer.text()
        self._completion_terminal.set()
        self._buffer.write(data[marker_at + len(marker) :])
        return
      retained = 0
      for size in range(min(len(data), len(marker) - 1), 0, -1):
        if data.endswith(marker[:size]):
          retained = size
          break
      self._buffer.write(data[:-retained] if retained else data)
      self._completion_pending = data[-retained:] if retained else b""

  def _abandon_completion(self) -> None:
    with self._completion_lock:
      if self._completion_terminal.is_set():
        return
      self._buffer.write(self._completion_pending)
      self._completion_pending = b""
      self._completion_terminal.set()

  def _wait_for_completion(self) -> str | None:
    self._completion_terminal.wait()
    return self._completion_output

  def _report(self) -> None:
    status: int | None = None
    try:
      status = self._read_status()
      with self._callback_lock:
        self._status = status
    finally:
      self._status_known.set()
    if status is not None:
      output = self._wait_for_completion()
      if output is None:
        self._drain_grace()
      with self._callback_lock:
        callbacks = self._finalize_locked(status, output)
      for callback in callbacks:
        callback()

  def _watch(self) -> None:
    exit_code = self._proc.wait()
    if self._wake_write >= 0:
      try:
        os.write(self._wake_write, b"x")
      except OSError:
        pass
      os.close(self._wake_write)
    self._status_known.wait()
    with self._callback_lock:
      use_exit_code = self._status is None
    if use_exit_code:
      self._abandon_completion()
      self._drain_grace()
    delivered = self._reap_group()
    with self._callback_lock:
      self._reaped = True
      callbacks = self._finalize_locked(exit_code) if use_exit_code else ()
      reap_callback, self._reap_callback = self._reap_callback, None
    for callback in callbacks:
      callback()
    if reap_callback is not None:
      reap_callback()
    if delivered and self._journal is not None:
      _record_journal(self._pid, active=False, journal=self._journal)
    with _live_lock:
      _live_handles.discard(self)
      _activity_order.append(self._activity_id)
      while len(_activity_order) > _ACTIVITY_HISTORY_CAP:
        _activity_handles.pop(_activity_order.popleft(), None)

  def _reap_group(self) -> bool:
    try:
      os.killpg(self._pid, 0)
    except ProcessLookupError:
      return True
    except PermissionError:
      pass
    return _signal_group(self._pid, signal.SIGKILL)

  def _read_status(self) -> int | None:
    if self._status_read < 0:
      return None
    try:
      with selectors.DefaultSelector() as sel:
        sel.register(self._status_read, selectors.EVENT_READ)
        sel.register(self._wake_read, selectors.EVENT_READ)
        line = b""
        while b"\n" not in line:
          ready = {key.fd for key, _ in sel.select()}
          if self._status_read not in ready:
            break
          chunk = os.read(self._status_read, 64)
          if not chunk:
            break
          line += chunk
      return int(line)
    except (OSError, ValueError):
      return None
    finally:
      os.close(self._status_read)
      os.close(self._wake_read)

  def _drain_grace(self) -> None:
    deadline = time.monotonic() + 0.5
    size = self._buffer.size()
    while time.monotonic() < deadline:
      if self._eof.wait(0.05):
        return
      if self._pipe_pending() or self._pump_transfer:
        size = self._buffer.size()
        continue
      current = self._buffer.size()
      if current == size:
        return
      size = current

  def _pipe_pending(self) -> bool:
    if self._eof.is_set():
      return False
    stdout = self._proc.stdout
    if stdout is None:
      return False
    try:
      pending = struct.unpack(
        "i", fcntl.ioctl(stdout.fileno(), termios.FIONREAD, struct.pack("i", 0))
      )[0]
    except (OSError, ValueError):
      return False
    return pending > 0

  def _finalize_locked(
    self, exit_code: int, output: str | None = None
  ) -> list[Callable[[], None]]:
    self._result = BashResult(
      exit_code=exit_code,
      output=self._buffer.text() if output is None else output,
      duration=time.monotonic() - self._started,
    )
    self._done.set()
    callbacks, self._callbacks = self._callbacks, []
    return callbacks

  def _add_done_callback(self, callback: Callable[[], None]) -> None:
    with self._callback_lock:
      if not self._done.is_set():
        self._callbacks.append(callback)
        return
    callback()

  def _note_result_consumed(self, awaiter: asyncio.Task[Any] | None = None) -> None:
    """Record a result read that reaches the model: only reads during a live
    cell count (a detached reader between turns must keep the notice — it is
    the idle session's only wake-up), and an awaiting reader must be one the
    live cell waits for."""
    if not self._done.is_set():
      return
    owner = _live_cell_owner()
    if owner is None:
      return
    if awaiter is not None and not _creating_cell_waits_for(owner, awaiter):
      return
    with self._callback_lock:
      if self._result_consumed:
        return
      self._result_consumed = True
      notice, self._consumed_notice = self._consumed_notice, None
    if notice is not None:
      notice()

  def _schedule_background_completion_notice(self) -> None:
    cell_finished = self._creating_cell_finished
    if cell_finished is None:
      return
    try:
      loop = asyncio.get_running_loop()
    except RuntimeError:
      return
    from . import repl

    activity = {"id": self._activity_id, "pid": self._pid, "active": True}
    repl.emit({"application/vnd.eukhe.bash-activity+json": activity})
    notice = self._notify_background_completion(cell_finished, activity)
    try:
      task = loop.create_task(notice)
    except BaseException:
      self.kill(signal.SIGKILL)
      notice.close()
      repl.emit(
        {"application/vnd.eukhe.bash-activity+json": {**activity, "active": False}}
      )
      raise
    task.add_done_callback(_consume_notice_task)

  async def _notify_background_completion(
    self, cell_finished: asyncio.Event, activity: dict[str, Any]
  ) -> None:
    from . import repl

    try:
      result = await self._wait()
      await self._wait_reaped()
      await cell_finished.wait()
      if (
        self._awaited_by_creating_cell or self._result_consumed or not repl.is_active()
      ):
        return
      command = _capped(self.command)
      completion: dict[str, Any] = {
        "type": "bash.completed",
        "pid": self._pid,
        "command": command,
        "exitCode": result.exit_code,
      }
      if self._stopped_by is not None and result.exit_code != 0:
        completion["stoppedBy"] = self._stopped_by
      reply = await repl.host_request(completion)
      if isinstance(reply, dict) and reply.get("status") == "ok":
        self._noticed = True
        self._arm_consumed_notice(command)
      else:
        sys.stderr.write(
          f"Background bash completion follow-up for pid {self._pid} was not accepted. "
          "Inspect the saved handle with poll(), output(), or tail().\n"
        )
    except (OSError, RuntimeError):
      return
    finally:
      repl.emit(
        {"application/vnd.eukhe.bash-activity+json": {**activity, "active": False}}
      )

  def _arm_consumed_notice(self, command: str) -> None:
    dispatch = functools.partial(self._notify_result_consumed, command)

    with self._callback_lock:
      if not self._result_consumed:
        self._consumed_notice = dispatch
        return
    dispatch()

  def _notify_result_consumed(self, command: str) -> None:
    """Ship the withdrawal inside the read, ahead of the cell's done event.

    The host delivers a queued notice at the reading cell's turn boundary,
    which begins when that cell's done event is processed: a withdrawal
    frame that leaves the kernel after done arrives too late, and the stale
    notice wakes the model anyway. Reads happen inside a live cell, so
    writing the frame right here puts it ahead of done on the wire, where
    the host must withdraw before it can dispatch. The reply never matters
    (unknown reply ids are dropped), so the request is fire-and-forget:
    no future to await, no event-loop hop that could run after the cell.
    """
    from . import repl

    repl._send_unanswered(
      {"type": "bash.consumed", "pid": self._pid, "command": command}
    )

  async def _wait_reaped(self) -> None:
    loop = asyncio.get_running_loop()
    future: asyncio.Future[None] = loop.create_future()

    def wake() -> None:
      try:
        loop.call_soon_threadsafe(lambda: future.done() or future.set_result(None))
      except RuntimeError:
        pass

    with self._callback_lock:
      if self._reaped:
        return
      self._reap_callback = wake
    try:
      await future
    finally:
      with self._callback_lock:
        if self._reap_callback is wake:
          self._reap_callback = None

  async def _wait(self) -> BashResult:
    loop = asyncio.get_running_loop()
    fut: asyncio.Future[None] = loop.create_future()

    def _wake() -> None:
      try:
        loop.call_soon_threadsafe(lambda: fut.done() or fut.set_result(None))
      except RuntimeError:
        pass

    self._add_done_callback(_wake)
    await fut
    assert self._result is not None
    return self._result

  async def _wait_owned(self) -> BashResult:
    try:
      return await self._wait()
    except asyncio.CancelledError:
      self._stop("interrupt", grace=_CANCEL_TERM_GRACE)
      confirm = asyncio.ensure_future(self._confirm_group_exit())
      while not confirm.done():
        try:
          await asyncio.shield(confirm)
        except asyncio.CancelledError:
          continue
      raise

  async def _confirm_group_exit(self) -> None:
    if not await self._await_group_death(_CANCEL_TERM_GRACE):
      _signal_group(self._pid, signal.SIGKILL)
      await self._await_group_death(_CANCEL_KILL_WAIT)

  def _group_alive(self) -> bool:
    try:
      os.killpg(self._pid, 0)
    except ProcessLookupError:
      return False
    except PermissionError:
      pass
    return True

  async def _await_group_death(self, timeout: float) -> bool:
    deadline = time.monotonic() + timeout
    while self._group_alive():
      if time.monotonic() >= deadline:
        return False
      await asyncio.sleep(0.02)
    return True

  def _abort_spawn(self) -> None:
    for fd in (self._status_read, self._wake_read, self._wake_write):
      if fd >= 0:
        try:
          os.close(fd)
        except OSError:
          pass
    self._status_read = self._wake_read = self._wake_write = -1
    delivered = _signal_group(self._pid, signal.SIGKILL)
    if self._proc.stdout is not None:
      self._proc.stdout.close()
    try:
      self._proc.wait(timeout=5)
    except (OSError, subprocess.SubprocessError):
      pass
    self._reaped = True
    with _live_lock:
      _live_handles.discard(self)
      _activity_handles.pop(self._activity_id, None)
    if delivered and self._journal is not None:
      _record_journal(self._pid, active=False, journal=self._journal)

  def __await__(self) -> Generator[Any, None, BashResult]:
    try:
      current_task = asyncio.current_task()
    except RuntimeError:
      current_task = None
    creating_cell_waited = _creating_cell_waits_for(
      self._creating_cell_task, current_task
    )
    owned = not self._released
    wait = self._wait_owned() if owned else self._wait()
    self._released = True
    completed = False
    try:
      result = yield from wait.__await__()
      completed = True
      return result
    finally:
      if (completed or owned) and (
        creating_cell_waited
        or _creating_cell_waits_for(self._creating_cell_task, current_task)
      ):
        self._awaited_by_creating_cell = True
      if completed:
        self._note_result_consumed(current_task)

  def __reduce__(self) -> NoReturn:
    raise TypeError("cannot pickle 'BashHandle' object: live process handle")

  def __repr__(self) -> str:
    state = f"exit_code={self._result.exit_code}" if self._result else "running"
    return f"<BashHandle pid={self._pid} {state} command={self.command!r}>"


def bash(command: str) -> BashHandle:
  """Start a shell command immediately; await the handle for the result.

  `await bash(cmd)` is a one-shot: cancelling the await (e.g. an interrupt)
  kills the command's process group. `h = bash(cmd)` used as a background
  handle (any .pid/.running/.output()/.tail()/.poll()/.kill() access before
  the first await) survives cancellation; awaiting it only waits. Leak
  containment uses process groups plus the orphan journal.
  Output written after the completion fence (e.g. by an EXIT trap or a
  background job) is not in BashResult.output but stays visible via
  handle.output()/tail().
  """
  if not isinstance(command, str) or not command:
    raise TypeError("command must be a non-empty str")
  _install_shutdown_hook()
  handle = BashHandle(command)
  from . import repl

  repl.emit(
    {
      _BASH_COMMAND_MIME: {
        "command": _capped(command),
        "lines": sum(1 for line in command.splitlines() if line.strip()),
      }
    }
  )
  return handle


def _shell() -> str:
  override = os.environ.get("EUKHE_BASH_SHELL")
  if override:
    if not os.path.isabs(override):
      raise ValueError("EUKHE_BASH_SHELL must be an absolute path")
    return override
  shell = shutil.which("bash")
  return shell or "/bin/sh"


def _with_prefix(command: str) -> str:
  prefix = os.environ.get("EUKHE_BASH_COMMAND_PREFIX")
  return f"{prefix}\n{command}" if prefix else command


def _fence_printf() -> str:
  path = shutil.which("printf", path=os.confstr("CS_PATH") or os.defpath)
  if path and "'" not in path:
    return f"'{path}'"
  return "\\command -p printf"


def _status_script(command: str, completion_a: str, completion_b: str) -> str:
  emit = _fence_printf()
  return (
    f"exec {_STATUS_FD}>&0 {_OUTPUT_FD}>&1 0</dev/null\n"
    f"read -r _eukhe_gate <&{_STATUS_FD} || exit 127\n"
    "{\n"
    f"{command}\n"
    f"}} {_OUTPUT_FD}>&- {_STATUS_FD}>&-\n"
    "__eukhe_status=$?\n"
    "\\set +x\n"
    f"{emit} '\\036eukhe-complete:%s%s\\037' "
    f"'{completion_a}' '{completion_b}' >&{_OUTPUT_FD} || exit \"$__eukhe_status\"\n"
    f"{emit} '%s\\n' \"$__eukhe_status\" >&{_STATUS_FD}\n"
    f"exec {_OUTPUT_FD}>&- {_STATUS_FD}>&-\n"
    "wait\n"
    'exit "$__eukhe_status"\n'
  )


def _child_env() -> dict[str, str]:
  """Environment for kernel-spawned shell commands.

  Same non-interactive guard as the coding-agent shell tool
  (packages/coding-agent/src/utils/shell.ts): agent shell commands have no
  usable stdin, so interactive prompts (git commit without -m opening
  $EDITOR, credential asks, pagers) can only hang. Fail fast or no-op
  instead. Deliberately overrides inherited terminal settings; a
  per-command inline assignment (`GIT_EDITOR=vim git commit`) still wins
  because it replaces the exported value for that command.
  """
  return {
    **os.environ,
    "NO_COLOR": "1",
    "TERM": "dumb",
    "CLICOLOR": "0",
    "FORCE_COLOR": "0",
    "GIT_EDITOR": "true",
    "GIT_SEQUENCE_EDITOR": "true",
    "GIT_TERMINAL_PROMPTS": "0",
    "GIT_ASKPASS": "true",
    "SSH_ASKPASS_REQUIRE": "never",
    "EDITOR": "true",
    "VISUAL": "true",
    "PAGER": "cat",
    "GIT_PAGER": "cat",
    "DEBIAN_FRONTEND": "noninteractive",
  }


def _signal_group(pid: int, sig: int) -> bool:
  """True when the signal was delivered or the group is already gone."""
  try:
    os.killpg(pid, sig)
  except ProcessLookupError:
    return True
  except OSError:
    return False
  return True


def _process_start_id(pid: int) -> str | None:
  try:
    with open(f"/proc/{pid}/stat", "r") as f:
      stat = f.read()
    fields = stat[stat.rindex(")") + 2 :].split(" ")
    if len(fields) > 19 and fields[19]:
      return f"proc:{fields[19]}"
  except (OSError, ValueError):
    pass
  try:
    ps = "/bin/ps" if sys.platform == "darwin" else "ps"
    out = subprocess.run(
      [ps, "-p", str(pid), "-o", "lstart="],
      capture_output=True,
      text=True,
      timeout=5,
      env={**os.environ, "LC_ALL": "C", "LC_TIME": "C", "LANG": "C", "TZ": "UTC"},
    ).stdout.strip()
    return f"ps:{out}" if out else None
  except (OSError, subprocess.SubprocessError):
    return None


@dataclass(frozen=True)
class _JournalTarget:
  """A configured orphan journal: its file and the kernel owner's pid."""

  path: str
  owner_pid: int


@dataclass(frozen=True)
class _BadJournal:
  """A journal is configured, but its owner pid is not a number."""


def _journal_target() -> _JournalTarget | _BadJournal | None:
  path = os.environ.get("EUKHE_INTERNAL_ORPHAN_PROCESS_JOURNAL")
  owner = os.environ.get("EUKHE_KERNEL_OWNER_PID")
  if not path or not owner:
    return None
  try:
    return _JournalTarget(path=path, owner_pid=int(owner))
  except ValueError:
    return _BadJournal()


def _record_journal(pid: int, active: bool, journal: _JournalTarget) -> bool:
  start_id = _process_start_id(pid) if active else None
  if active and start_id is None:
    return False
  record: dict[str, Any] = {
    "version": 1,
    "pid": pid,
    "ownerPid": journal.owner_pid,
    "kernelPid": os.getpid(),
    **({"processStartId": start_id} if start_id else {}),
    "active": active,
    "recordedAt": datetime.now(timezone.utc).isoformat(),
  }
  data = (json.dumps(record) + "\n").encode()
  try:
    fd = os.open(journal.path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
    try:
      view = memoryview(data)
      while view:
        written = os.write(fd, view)
        if written <= 0:
          return False
        view = view[written:]
      os.fsync(fd)
    finally:
      os.close(fd)
  except OSError:
    return False
  return True


def _kill_live_handles() -> None:
  with _live_lock:
    handles = list(_live_handles)
  for handle in handles:
    delivered = _signal_group(handle._pid, signal.SIGKILL)
    if delivered and handle._journal is not None:
      _record_journal(handle._pid, active=False, journal=handle._journal)


def _install_shutdown_hook() -> None:
  global _hook_installed
  with _hook_lock:
    if _hook_installed:
      return
    _hook_installed = True
  atexit.register(_kill_live_handles)


def _cap_activity_rows(
  rows: list[dict[str, Any]], frame_fields: dict[str, Any] | None = None
) -> list[dict[str, Any]]:
  """Apply finished-first eviction in linear encoded work, preserving row order."""
  if not rows:
    return rows
  sizes = [len(json.dumps(row)) for row in rows]
  size = len(json.dumps({**(frame_fields or {}), "activities": []}))
  size += sum(sizes) + 2 * (len(rows) - 1)
  if size <= 16_384 or len(rows) <= 1:
    return rows
  remaining = len(rows)
  removed: set[int] = set()
  for running in (False, True):
    for index, row in enumerate(rows):
      if size <= 16_384 or remaining <= 1:
        return [row for index, row in enumerate(rows) if index not in removed]
      if (row["status"] == "running") == running:
        removed.add(index)
        size -= sizes[index] + 2
        remaining -= 1
  return rows


def activity_request(
  action: str,
  activity_id: str | None = None,
  lines: int = 50,
  *,
  frame_fields: dict[str, Any] | None = None,
) -> dict[str, Any]:
  """Inspect/stop only handles created by this kernel; called off the cell queue."""
  with _live_lock:
    if action == "list":
      handles = list(_activity_handles.items())
    else:
      handle = _activity_handles.get(activity_id or "")
      if handle is None:
        raise KeyError("Unknown kernel bash activity")
  if action == "list":
    rows = []
    for key, handle in handles:
      with handle._callback_lock:
        result = handle._result
        reaped = handle._reaped
      rows.append(
        {
          "id": key,
          "command": handle.command[:512],
          "pid": handle._pid,
          "startedAt": handle._started_at,
          "durationMs": int(
            (result.duration if result else time.monotonic() - handle._started) * 1000
          ),
          "status": "finished" if reaped else "running",
          "exitCode": result.exit_code if result else None,
          "outputBytes": handle._buffer.written(),
        }
      )
    return {"activities": _cap_activity_rows(rows, frame_fields)}
  if action == "tail":
    if isinstance(lines, bool) or not isinstance(lines, int) or not 1 <= lines <= 200:
      raise ValueError("lines must be an integer between 1 and 200")
    tail = "\n".join(handle._buffer.text().splitlines()[-lines:])
    payload = tail.encode("utf-8")[-16_384:].decode("utf-8", errors="replace")
    while len(json.dumps({"tail": payload})) > 16_384:
      excess = len(json.dumps({"tail": payload})) - 16_384
      keep = max(1, len(payload) - excess // 6 - 1)
      payload = payload[-keep:]
    return {"activityId": activity_id, "tail": payload}
  if action == "kill":
    if handle._reaped:
      return {"activityId": activity_id, "killed": False}
    handle._stop("user")
    return {"activityId": activity_id, "killed": True}
  raise ValueError("Unknown kernel bash action")
