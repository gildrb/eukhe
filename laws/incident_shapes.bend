import Base
import ../bend/shape.bend as S
import ../bend/incident_shapes.bend as IS

def sp_dark() -> S.Cls:
  S.Cls{S.Space{}, True{}, False{}}

def sp_blank() -> S.Cls:
  S.Cls{S.Space{}, False{}, False{}}

def sp_but(+c: U32) -> S.Cls:
  S.Cls{S.Codes{[S.Rg{c, c}]}, True{}, False{}}

def sp_hex() -> S.Cls:
  S.Cls{S.Codes{[S.Rg{48, 57}, S.Rg{97, 102}]}, False{}, False{}}

def sp_digit() -> S.Cls:
  S.Cls{S.Codes{[S.Rg{48, 57}]}, False{}, False{}}

def sp_token() -> S.Piece:
  S.Run{sp_dark(), 1n, None{}}

def sp_number() -> S.Piece:
  S.Run{sp_digit(), 1n, None{}}

def sp_rest() -> S.Piece:
  S.Run{sp_but(10), 1n, None{}}

def sp_twelve_hex() -> S.Piece:
  S.Run{sp_hex(), 12n, Some{12n}}

def sp_t(s: String) -> S.Piece:
  S.Lit{s}

def sp_cap(p: S.Piece) -> S.Piece:
  S.Cap{[p]}

def sp_or(a: String, b: String) -> S.Piece:
  S.Alt{[S.Lit{a}], [S.Lit{b}]}

def sp_or_none(a: String) -> S.Piece:
  S.Opt{[S.Lit{a}]}

def sp_line(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.AtStart{}, ps, True{}}

def sp_starts(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.AtStart{}, ps, False{}}

def sp_holds(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.Anywhere{}, ps, False{}}

def sp_table() -> List<&2, S.Shape>:
  [sp_line([sp_or_none("eukhe-"), sp_t("worker-"), S.Run{sp_hex(), 1n, None{}}, sp_t("-"), sp_cap(sp_twelve_hex()), sp_or_none(".sock")]),
   sp_line([sp_t("Session worker "), sp_cap(sp_twelve_hex()), sp_t(" stderr:"), sp_or_none(" "), sp_cap(S.Run{S.Cls{S.Codes{[]}, True{}, False{}}, 0n, None{}})]),
   sp_line([sp_t("Eukhe daemon supervisor "), sp_token(), sp_t(" listening on "), sp_token()]),
   sp_line([sp_t("Eukhe daemon listening on "), sp_token()]),
   sp_line([sp_or("uncaught exception", "unhandled rejection"), sp_t(": "), sp_cap(sp_rest())]),
   sp_starts([sp_or("uncaught exception", "unhandled rejection"), sp_t(": ")]),
   sp_line([sp_t("shutting down (exit "), sp_cap(sp_number()), sp_t("); closing "), sp_cap(sp_number()), sp_t(" active session(s)")]),
   sp_line([sp_t("received "), sp_cap(sp_token()), sp_t("; shutting down")]),
   sp_line([sp_t("shutdown command received over socket; "), sp_cap(sp_number()), sp_t(" active session(s) will be closed")]),
   sp_line([sp_t("Passivated idle child sessionId="), sp_cap(sp_token()), sp_t(" name="), S.Cap{[S.Alt{[sp_t("\""), S.Run{sp_but(34), 0n, None{}}, sp_t("\"")], [sp_token()]}]}, sp_t(" idleMinutes="), sp_cap(sp_number())]),
   sp_line([sp_t("Daemon supervisor startup failed: "), sp_cap(sp_rest())]),
   sp_line([sp_t("Supervisor command "), sp_cap(sp_token()), sp_t(" failed: "), sp_cap(sp_rest())]),
   sp_line([sp_t("daemon command \""), sp_cap(S.Run{sp_but(34), 1n, None{}}), sp_t("\" failed: "), sp_cap(sp_rest())]),
   sp_line([sp_or("Failed", "could not"), sp_or_none(" to"), sp_t(" catch up "), sp_or_none("snapshot "), sp_t("client "), sp_token(), S.Opt{[sp_t(" for "), sp_cap(sp_token())]}, sp_t(": "), sp_cap(sp_rest())]),
   sp_line([sp_t("Could not list heartbeats from a worker: "), sp_cap(sp_rest())]),
   sp_line([sp_t("Recovered worker "), sp_cap(sp_token()), sp_t(" without replaying uncertain operations: "), sp_cap(sp_rest())]),
   sp_line([sp_t("Recovered worker "), sp_cap(sp_token())]),
   sp_line([sp_t("Could not adopt worker "), sp_cap(sp_token()), sp_t(": "), sp_cap(sp_rest())]),
   sp_line([sp_t("Could not recover worker "), sp_cap(sp_token()), sp_t(": "), sp_cap(sp_rest())]),
   sp_line([sp_t("Worker "), sp_cap(sp_token()), sp_t(" failed after three recovery attempts")]),
   sp_line([sp_t("Worker "), sp_cap(sp_token()), sp_t(" is unresponsive; parked failed after "), sp_number(), sp_t(" probe rounds")]),
   sp_line([sp_t("Reclaimed stale registration for stopped worker "), sp_cap(sp_token())]),
   sp_line([sp_t("Migrated "), sp_cap(sp_number()), sp_t(" scheduled jobs into session artifacts")]),
   sp_line([sp_t("launched replacement supervisor on "), sp_token()]),
   sp_line([sp_t("Woke session worker for a due scheduled job: "), sp_token()]),
   sp_line([sp_t("Evicted idle worker "), sp_cap(sp_token()), sp_t(" root="), S.Run{sp_dark(), 0n, None{}}, sp_t(" idleMinutes="), sp_cap(sp_number()), sp_t(" sessions="), sp_cap(sp_number())]),
   sp_line([sp_t("Evicted empty session worker "), sp_cap(sp_token()), sp_t(" root="), sp_token(), sp_t(" on last client detach")]),
   sp_holds([S.Fold{"authentication failed"}]),
   sp_holds([sp_t("Unknown active session: "), sp_cap(sp_token())]),
   sp_starts([S.Run{sp_blank(), 0n, None{}}, sp_t("at"), S.Run{sp_blank(), 1n, Some{1n}}]),
   sp_line([sp_t("["), sp_cap(S.Run{sp_but(93), 1n, None{}}), sp_t("]"), S.Run{sp_blank(), 0n, None{}}, sp_cap(S.Run{sp_but(10), 0n, None{}})])]

law incident_shapes_table:
  {IS.table() == sp_table() : List<&2, S.Shape>}

law incident_shapes_socket_example:
  {[S.first([IS.worker_socket()], "worker-98ed5cb228d2-5b1d3aeb91ee.sock"), S.first([IS.worker_socket()], "daemon.sock")] == [Some{S.Found{0n, S.Fit{0n, 37n, [Some{"5b1d3aeb91ee"}]}}}, None{}] : List<&2, Maybe<&2, S.Found>>}

def ex_body() -> List<&2, S.Shape>:
  [IS.worker_listening(), IS.crash_line(), IS.shutdown_exit(), IS.signal_shutdown(), IS.stop_requested(), IS.passivated()]

def ex_line() -> List<&2, S.Shape>:
  [IS.supervisor_listening(), IS.startup_failed(), IS.supervisor_command(), IS.daemon_command(), IS.catch_up(), IS.heartbeats_list(), IS.recovered(), IS.recovered_plain(), IS.adopt_failed(), IS.recover_failed(), IS.failed_after_retries(), IS.unresponsive(), IS.reclaimed(), IS.migrated(), IS.replacement(), IS.woke(), IS.evicted_idle(), IS.evicted_empty()]

law incident_shapes_stderr_example:
  {[S.first([IS.stderr_forward()], "Session worker 5b1d3aeb91ee stderr: uncaught exception: Error: write EPIPE"), S.first([IS.stack_frame()], "    at afterWriteDispatched (node:internal/stream_base_commons:159:15)")] == [Some{S.Found{0n, S.Fit{0n, 74n, [Some{"5b1d3aeb91ee"}, Some{"uncaught exception: Error: write EPIPE"}]}}}, Some{S.Found{0n, S.Fit{0n, 7n, []}}}] : List<&2, Maybe<&2, S.Found>>}

law incident_shapes_body_example:
  {[S.first(ex_body(), "Passivated idle child sessionId=feedface1234 name=\"\" idleMinutes=5"), S.first(ex_body(), "uncaught exception: Error: write EPIPE")] == [Some{S.Found{5n, S.Fit{0n, 66n, [Some{"feedface1234"}, Some{"\"\""}, Some{"5"}]}}}, Some{S.Found{1n, S.Fit{0n, 38n, [Some{"Error: write EPIPE"}]}}}] : List<&2, Maybe<&2, S.Found>>}

law incident_shapes_line_example:
  {[S.first(ex_line(), "Supervisor command attach failed: Error: Timed out waiting for daemon worker response to attach"), S.first(ex_line(), "Recovered worker 5b1d3aeb91ee without replaying uncertain operations: b, b, a, c, d, e")] == [Some{S.Found{2n, S.Fit{0n, 95n, [Some{"attach"}, Some{"Error: Timed out waiting for daemon worker response to attach"}]}}}, Some{S.Found{6n, S.Fit{0n, 86n, [Some{"5b1d3aeb91ee"}, Some{"b, b, a, c, d, e"}]}}}] : List<&2, Maybe<&2, S.Found>>}

law incident_shapes_command_example:
  {[S.first([IS.auth_failed(), IS.unknown_session()], "Error: Worker authentication failed"), S.first([IS.auth_failed(), IS.unknown_session()], "Error: Unknown active session: aabbccddeeff")] == [Some{S.Found{0n, S.Fit{14n, 35n, []}}}, Some{S.Found{1n, S.Fit{7n, 43n, [Some{"aabbccddeeff"}]}}}] : List<&2, Maybe<&2, S.Found>>}

law incident_shapes_daemon_line_example:
  {[S.first([IS.daemon_line()], "[2026-09-10T20:23:24.945Z] uncaught exception: Error: write EPIPE"), S.first([IS.daemon_line()], "[]"), S.first([IS.daemon_line()], "not a log line")] == [Some{S.Found{0n, S.Fit{0n, 65n, [Some{"2026-09-10T20:23:24.945Z"}, Some{"uncaught exception: Error: write EPIPE"}]}}}, None{}, None{}] : List<&2, Maybe<&2, S.Found>>}
