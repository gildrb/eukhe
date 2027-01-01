import Base
import ./wire.bend as W
import ./ffi_retry.bend as R
import ./transmission.bend as T

def malformed() -> String:
  W.err("transmission: malformed request")

def field(d: W.Dec<Bool>, next: Bool -> String -> String) -> String:
  match d:
    case W.Bad{}:
      malformed()
    case W.Got{value, rest}:
      next(value, rest)

def finish(durable: Bool, primary: Bool, candidate: Bool, unsent: Bool, emitted: Bool, d: W.Dec<Maybe<&2, Nat>>) -> String:
  match d:
    case W.Got{status, SNil{}}:
      W.put_bool(T.admit(durable, primary, candidate, unsent, emitted, status), "")
    case _:
      malformed()

def emitted(durable: Bool, primary: Bool, candidate: Bool, unsent: Bool, emitted: Bool, rest: String) -> String:
  finish(durable, primary, candidate, unsent, emitted, R.get_mnat(rest))

def unsent(durable: Bool, primary: Bool, candidate: Bool, unsent: Bool, rest: String) -> String:
  field(W.get_bool(rest), emitted(durable, primary, candidate, unsent))

def candidate(durable: Bool, primary: Bool, candidate: Bool, rest: String) -> String:
  field(W.get_bool(rest), unsent(durable, primary, candidate))

def primary(durable: Bool, primary: Bool, rest: String) -> String:
  field(W.get_bool(rest), candidate(durable, primary))

def durable(durable: Bool, rest: String) -> String:
  field(W.get_bool(rest), primary(durable))

def ffi(input: String) -> String:
  field(W.get_bool(input), durable)
