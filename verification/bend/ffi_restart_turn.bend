import Base
import ./wire.bend as W
import ./restart_turn.bend as Rt

def get_req.reopened(r: W.Dec<Nat>) -> W.Dec<Rt.Fact>:
  match r:
    case W.Got{n, s}:
      W.Got{Rt.Reopened{n}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.tag(t: Nat, s: String) -> W.Dec<Rt.Fact>:
  match t:
    case 0n:
      get_req.reopened(W.get_nat(s))
    case 1n:
      W.Got{Rt.GaveUp{Rt.Clear{}}, s}
    case 2n:
      W.Got{Rt.GaveUp{Rt.Unsettled{}}, s}
    case 3n:
      W.Got{Rt.GaveUp{Rt.Ended{}}, s}
    case 4n+u:
      W.Bad{}

def get_req.start(r: W.Dec<Nat>) -> W.Dec<Rt.Fact>:
  match r:
    case W.Got{t, s}:
      get_req.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Rt.Fact>:
  get_req.start(W.get_nat(s))

def put_next(x: Rt.Next) -> String:
  match x:
    case Rt.Continue{n}:
      W.put_nat(0n, W.put_nat(n, ""))
    case Rt.End{n}:
      W.put_nat(1n, W.put_nat(n, ""))
    case Rt.Relaunch{}:
      W.put_nat(2n, "")
    case Rt.Retire{}:
      W.put_nat(3n, "")

def ffi.done(f: Rt.Fact, end: Bool) -> String:
  match end:
    case True{}:
      put_next(Rt.next(f))
    case False{}:
      W.err("restart_turn: malformed request")

def ffi.got(r: W.Dec<Rt.Fact>) -> String:
  match r:
    case W.Got{f, +s}:
      ffi.done(f, W.end(s))
    case W.Bad{}:
      W.err("restart_turn: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
