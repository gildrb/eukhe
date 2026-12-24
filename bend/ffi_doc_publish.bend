import Base
import ./wire.bend as W
import ./doc_publish.bend as P

type Req is Data:
  Req{rebases: Nat, seen: P.Seen}

def get_req.seen(+k: Nat, n: Nat, s: String) -> W.Dec<Req>:
  match n:
    case 0n:
      W.Got{Req{k, P.Same{}}, s}
    case 1n+a:
      match a:
        case 0n:
          W.Got{Req{k, P.Gone{}}, s}
        case 1n+b:
          match b:
            case 0n:
              W.Got{Req{k, P.Moved{}}, s}
            case 1n+c:
              W.Bad{}

def get_req.tag(+k: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_req.seen(k, n, s)
    case W.Bad{}:
      W.Bad{}

def get_req.rebases(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{+k, s}:
      get_req.tag(k, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.rebases(W.get_nat(s))

def put_step(p: P.Step) -> String:
  match p:
    case P.Place{}:
      W.put_nat(0n, "")
    case P.Rebase{}:
      W.put_nat(1n, "")
    case P.Refuse{}:
      W.put_nat(2n, "")

def answer(q: Req) -> String:
  match q:
    case Req{k, s}:
      put_step(P.step(k, s))

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("doc_publish: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("doc_publish: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
