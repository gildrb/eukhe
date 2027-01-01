import Base
import ./wire.bend as W
import ./trial_gate.bend as T

def answer(d: T.Decision) -> String:
  match d:
    case T.FreezeTrial{}:
      W.put_nat(0n, "")
    case T.ScreenTrial{}:
      W.put_nat(1n, "")
    case T.StaleTrial{}:
      W.put_nat(2n, "")
    case T.DriftTrial{}:
      W.put_nat(3n, "")

def malformed() -> String:
  W.err("trial_gate: malformed request")

def rules(batch: Bool, pinned: Bool, source: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{same, SNil{}}:
      answer(T.decide(same, source, batch, pinned))
    case _:
      malformed()

def source(batch: Bool, pinned: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{same, rest}:
      rules(batch, pinned, same, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def pinned(batch: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{matched, rest}:
      source(batch, matched, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def batch(d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{present, rest}:
      pinned(present, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  batch(W.get_bool(input))
