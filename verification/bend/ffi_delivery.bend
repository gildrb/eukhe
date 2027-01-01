import Base
import ./wire.bend as W
import ./delivery.bend as D

def malformed() -> String:
  W.err("delivery: malformed request")

def field(d: W.Dec<Bool>, next: Bool -> String -> String) -> String:
  match d:
    case W.Bad{}:
      malformed()
    case W.Got{value, rest}:
      next(value, rest)

def answer(result: D.Outcome) -> String:
  match result:
    case D.Denied{_}:
      W.put_bool(False{}, "")
    case D.PermitSpent{}:
      W.put_bool(True{}, "")

def finish(facts: D.Facts, unused: Bool, rest: String) -> String:
  match rest:
    case SNil{}:
      answer(D.step(unused, facts))
    case SCon{_, _}:
      malformed()

def current(authorized: Bool, bound: Bool, settled: Bool, certified: Bool, current: Bool, rest: String) -> String:
  field(W.get_bool(rest), finish(D.Facts{authorized, bound, settled, certified, current}))

def certified(authorized: Bool, bound: Bool, settled: Bool, certified: Bool, rest: String) -> String:
  field(W.get_bool(rest), current(authorized, bound, settled, certified))

def settled(authorized: Bool, bound: Bool, settled: Bool, rest: String) -> String:
  field(W.get_bool(rest), certified(authorized, bound, settled))

def bound(authorized: Bool, bound: Bool, rest: String) -> String:
  field(W.get_bool(rest), settled(authorized, bound))

def authorized(authorized: Bool, rest: String) -> String:
  field(W.get_bool(rest), bound(authorized))

def ffi(input: String) -> String:
  field(W.get_bool(input), authorized)
