import Base
import ./wire.bend as W
import ./gateway_backoff.bend as Gb

def get_req.some(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match r:
    case W.Got{d, s}:
      W.Got{Some{d}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n:
      get_req.some(W.get_nat(s))
    case 2n+u:
      W.Bad{}

def get_req.start(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match r:
    case W.Got{t, s}:
      get_req.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Maybe<&2, Nat>>:
  get_req.start(W.get_nat(s))

def ffi.done(m: Maybe<&2, Nat>, end: Bool) -> String:
  match end:
    case True{}:
      W.put_nat(Gb.next(m), "")
    case False{}:
      W.err("gateway_backoff: malformed request")

def ffi.got(r: W.Dec<Maybe<&2, Nat>>) -> String:
  match r:
    case W.Got{m, +s}:
      ffi.done(m, W.end(s))
    case W.Bad{}:
      W.err("gateway_backoff: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
