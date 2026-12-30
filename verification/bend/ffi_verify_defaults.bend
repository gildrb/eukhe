import Base
import ./wire.bend as W
import ./verify_defaults.bend as D

def answer(plan: D.Defaults) -> String:
  match plan:
    case D.Keep{}:
      W.put_nat(0n, "")
    case D.Intent{}:
      W.put_nat(1n, "")
    case D.Test{}:
      W.put_nat(2n, "")

def malformed() -> String:
  W.err("verify_defaults: malformed request")

def ffi.discovered(assigned: Bool, changed: Bool, trusted: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{discovered, SNil{}}:
      answer(D.defaults(assigned, changed, trusted, discovered))
    case _:
      malformed()

def ffi.trusted(assigned: Bool, changed: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{trusted, rest}:
      ffi.discovered(assigned, changed, trusted, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi.changed(assigned: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{changed, rest}:
      ffi.trusted(assigned, changed, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi.assigned(d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{assigned, rest}:
      ffi.changed(assigned, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  ffi.assigned(W.get_bool(input))
