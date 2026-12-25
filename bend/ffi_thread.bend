import Base
import ./wire.bend as W
import ./thread.bend as Th

type Req is Data:
  Req{through: Nat, verbatim: Nat, starts: List<&2, Nat>}

def get_req.of(ns: List<&2, Nat>, s: String) -> W.Dec<Req>:
  match ns:
    case Nil{}:
      W.Bad{}
    case t <> more:
      match more:
        case Nil{}:
          W.Bad{}
        case v <> xs:
          W.Got{Req{t, v, xs}, s}

def get_req.got(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{ns, s}:
      get_req.of(ns, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.got(W.get_list(~Nat, ~W.get_nat, s))

def answer(q: Req) -> String:
  match q:
    case Req{t, v, xs}:
      W.put_nat(Th.history_lines(t, v, xs), "")

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("thread: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("thread: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
