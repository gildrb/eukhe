import Base
import ./shape.bend as S

def worker_socket() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Opt{[S.Lit{"eukhe-"}]}, S.Lit{"worker-"}, S.Run{S.Cls{S.Codes{[S.Rg{48, 57}, S.Rg{97, 102}]}, False{}, False{}}, 1n, None{}}, S.Lit{"-"}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}, S.Rg{97, 102}]}, False{}, False{}}, 12n, Some{12n}}]}, S.Opt{[S.Lit{".sock"}]}], True{}}

def stderr_forward() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Session worker "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}, S.Rg{97, 102}]}, False{}, False{}}, 12n, Some{12n}}]}, S.Lit{" stderr:"}, S.Opt{[S.Lit{" "}]}, S.Cap{[S.Run{S.Cls{S.Codes{[]}, True{}, False{}}, 0n, None{}}]}], True{}}

def supervisor_listening() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Eukhe daemon supervisor "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}, S.Lit{" listening on "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}], True{}}

def worker_listening() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Eukhe daemon listening on "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}], True{}}

def crash_line() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Alt{[S.Lit{"uncaught exception"}], [S.Lit{"unhandled rejection"}]}, S.Lit{": "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def crash_prefix() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Alt{[S.Lit{"uncaught exception"}], [S.Lit{"unhandled rejection"}]}, S.Lit{": "}], False{}}

def shutdown_exit() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"shutting down (exit "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{"); closing "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{" active session(s)"}], True{}}

def signal_shutdown() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"received "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{"; shutting down"}], True{}}

def stop_requested() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"shutdown command received over socket; "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{" active session(s) will be closed"}], True{}}

def passivated() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Passivated idle child sessionId="}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" name="}, S.Cap{[S.Alt{[S.Lit{"\""}, S.Run{S.Cls{S.Codes{[S.Rg{34, 34}]}, True{}, False{}}, 0n, None{}}, S.Lit{"\""}], [S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}]}, S.Lit{" idleMinutes="}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}], True{}}

def startup_failed() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Daemon supervisor startup failed: "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def supervisor_command() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Supervisor command "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" failed: "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def daemon_command() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"daemon command \""}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{34, 34}]}, True{}, False{}}, 1n, None{}}]}, S.Lit{"\" failed: "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def catch_up() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Alt{[S.Lit{"Failed"}], [S.Lit{"could not"}]}, S.Opt{[S.Lit{" to"}]}, S.Lit{" catch up "}, S.Opt{[S.Lit{"snapshot "}]}, S.Lit{"client "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}, S.Opt{[S.Lit{" for "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}]}, S.Lit{": "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def heartbeats_list() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Could not list heartbeats from a worker: "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def recovered() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Recovered worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" without replaying uncertain operations: "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def recovered_plain() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Recovered worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}], True{}}

def adopt_failed() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Could not adopt worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{": "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def recover_failed() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Could not recover worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{": "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 1n, None{}}]}], True{}}

def failed_after_retries() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" failed after three recovery attempts"}], True{}}

def unresponsive() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" is unresponsive; parked failed after "}, S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}, S.Lit{" probe rounds"}], True{}}

def reclaimed() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Reclaimed stale registration for stopped worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}], True{}}

def migrated() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Migrated "}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{" scheduled jobs into session artifacts"}], True{}}

def replacement() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"launched replacement supervisor on "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}], True{}}

def woke() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Woke session worker for a due scheduled job: "}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}], True{}}

def evicted_idle() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Evicted idle worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" root="}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 0n, None{}}, S.Lit{" idleMinutes="}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}, S.Lit{" sessions="}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}, 1n, None{}}]}], True{}}

def evicted_empty() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"Evicted empty session worker "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}, S.Lit{" root="}, S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}, S.Lit{" on last client detach"}], True{}}

def auth_failed() -> S.Shape:
  S.Shape{S.Anywhere{}, [S.Fold{"authentication failed"}], False{}}

def unknown_session() -> S.Shape:
  S.Shape{S.Anywhere{}, [S.Lit{"Unknown active session: "}, S.Cap{[S.Run{S.Cls{S.Space{}, True{}, False{}}, 1n, None{}}]}], False{}}

def stack_frame() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Run{S.Cls{S.Space{}, False{}, False{}}, 0n, None{}}, S.Lit{"at"}, S.Run{S.Cls{S.Space{}, False{}, False{}}, 1n, Some{1n}}], False{}}

def daemon_line() -> S.Shape:
  S.Shape{S.AtStart{}, [S.Lit{"["}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{93, 93}]}, True{}, False{}}, 1n, None{}}]}, S.Lit{"]"}, S.Run{S.Cls{S.Space{}, False{}, False{}}, 0n, None{}}, S.Cap{[S.Run{S.Cls{S.Codes{[S.Rg{10, 10}]}, True{}, False{}}, 0n, None{}}]}], True{}}

def table() -> List<&2, S.Shape>:
  [worker_socket(), stderr_forward(), supervisor_listening(), worker_listening(), crash_line(), crash_prefix(), shutdown_exit(), signal_shutdown(), stop_requested(), passivated(), startup_failed(), supervisor_command(), daemon_command(), catch_up(), heartbeats_list(), recovered(), recovered_plain(), adopt_failed(), recover_failed(), failed_after_retries(), unresponsive(), reclaimed(), migrated(), replacement(), woke(), evicted_idle(), evicted_empty(), auth_failed(), unknown_session(), stack_frame(), daemon_line()]

