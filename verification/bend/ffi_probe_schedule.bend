import Base
import ./wire.bend as W
import ./verify.bend as V
import ./ffi_strength.bend as FS
import ./probe_schedule.bend as P

def malformed() -> String:
  W.err("probe_schedule: malformed request")

def attempted(ended: V.Label, refuted: Bool, automatic: Bool, has_command: Bool, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{n, SNil{}}:
      W.put_bool(P.launch(ended, refuted, automatic, has_command, n), "")
    case _:
      malformed()

def command(ended: V.Label, refuted: Bool, automatic: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{has_command, rest}:
      attempted(ended, refuted, automatic, has_command, W.get_nat(rest))
    case W.Bad{}:
      malformed()

def project(ended: V.Label, refuted: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{automatic, rest}:
      command(ended, refuted, automatic, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def refutation(ended: V.Label, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{refuted, rest}:
      project(ended, refuted, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def outcome(d: W.Dec<V.Label>) -> String:
  match d:
    case W.Got{ended, rest}:
      refutation(ended, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  outcome(FS.get_vlabel(W.get_nat(input)))
