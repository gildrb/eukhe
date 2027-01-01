import Base
import ./wire.bend as W
import ./compact_deadline.bend as D

def malformed() -> String:
  W.err("compact_deadline: malformed request")

def answer(result: D.Decision) -> String:
  match result:
    case D.Cancel{}:
      W.put_nat(0n, "")
    case D.Proceed{}:
      W.put_nat(1n, "")
    case D.Recover{}:
      W.put_nat(2n, "")
    case D.DeadlineFailure{}:
      W.put_nat(3n, "")

def omissions(c: Bool, e: Bool, a: Bool, original: Nat, replacement: Nat, allowance: Nat, preserves: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{marked, SNil{}}:
      answer(D.decide(c, e, a, Some{D.Checkpoint{original, replacement, allowance, preserves, marked}}))
    case _:
      malformed()

def preserves(c: Bool, e: Bool, a: Bool, original: Nat, replacement: Nat, allowance: Nat, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{preserved, rest}:
      omissions(c, e, a, original, replacement, allowance, preserved, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def allowance(c: Bool, e: Bool, a: Bool, original: Nat, replacement: Nat, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{limit, rest}:
      preserves(c, e, a, original, replacement, limit, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def replacement(c: Bool, e: Bool, a: Bool, original: Nat, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{size, rest}:
      allowance(c, e, a, original, size, W.get_nat(rest))
    case W.Bad{}:
      malformed()

def original(c: Bool, e: Bool, a: Bool, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{size, rest}:
      replacement(c, e, a, size, W.get_nat(rest))
    case W.Bad{}:
      malformed()

def checkpoint(c: Bool, e: Bool, a: Bool, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{0n, SNil{}}:
      answer(D.decide(c, e, a, None{}))
    case W.Got{1n, rest}:
      original(c, e, a, W.get_nat(rest))
    case _:
      malformed()

def automatic(c: Bool, e: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{a, rest}:
      checkpoint(c, e, a, W.get_nat(rest))
    case W.Bad{}:
      malformed()

def expired(c: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{e, rest}:
      automatic(c, e, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def cancelled(d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{c, rest}:
      expired(c, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  cancelled(W.get_bool(input))
