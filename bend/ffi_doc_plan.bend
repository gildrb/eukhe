import Base
import ./wire.bend as W
import ./doc_plan.bend as Dp

type Req is Data:
  QContent{stored: Nat, version: Nat, ops: Bool}
  QPublishes{retire: Bool, change: Dp.Change, writes: Bool}

def get_content.ops(s1: Nat, v: Nat, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{o, s}:
      W.Got{QContent{s1, v, o}, s}
    case W.Bad{}:
      W.Bad{}

def get_content.version(s1: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{v, s}:
      get_content.ops(s1, v, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_content(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{s1, s}:
      get_content.version(s1, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_publishes.writes(re: Bool, c: Dp.Change, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{w, s}:
      W.Got{QPublishes{re, c, w}, s}
    case W.Bad{}:
      W.Bad{}

def get_publishes.change(re: Bool, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          get_publishes.writes(re, Dp.NoChange{}, W.get_bool(s))
        case 1n:
          get_publishes.writes(re, Dp.Fresh{}, W.get_bool(s))
        case 2n:
          get_publishes.writes(re, Dp.OfLoaded{}, W.get_bool(s))
        case 3n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_publishes(r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{re, s}:
      get_publishes.change(re, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          get_content(W.get_nat(s))
        case 1n:
          get_publishes(W.get_bool(s))
        case 2n+u:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def put_content(c: Dp.Content) -> String:
  match c:
    case Dp.Kept{}:
      W.put_nat(0n, "")
    case Dp.NewBase{}:
      W.put_nat(1n, "")
    case Dp.NewDelta{}:
      W.put_nat(2n, "")

def ffi.done(q: Req, end: Bool) -> String:
  match q:
    case QContent{s1, v, o}:
      match end:
        case True{}:
          put_content(Dp.content(s1, v, o))
        case False{}:
          W.err("doc_plan: input left after the request")
    case QPublishes{re, c, w}:
      match end:
        case True{}:
          W.put_bool(Dp.publishes(re, c, w), "")
        case False{}:
          W.err("doc_plan: input left after the request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("doc_plan: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(W.get_nat(input)))
