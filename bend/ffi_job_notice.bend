import Base
import ./wire.bend as W
import ./job_notice.bend as N

type Req is Data:
  Req{by: N.Stopper, taken: Bool}

def get_req.taken(by: N.Stopper, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{Req{by, t}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.by(n: Nat, s: String) -> W.Dec<Req>:
  match n:
    case 0n:
      get_req.taken(N.NoStop{}, W.get_bool(s))
    case 1n+a:
      match a:
        case 0n:
          get_req.taken(N.AgentStop{}, W.get_bool(s))
        case 1n+b:
          match b:
            case 0n:
              get_req.taken(N.UserStop{}, W.get_bool(s))
            case 1n+c:
              match c:
                case 0n:
                  get_req.taken(N.InterruptStop{}, W.get_bool(s))
                case 1n+d:
                  W.Bad{}

def get_req.tag(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_req.by(n, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.tag(W.get_nat(s))

def put_notice(n: N.Notice) -> String:
  match n:
    case N.Drops{}:
      W.put_nat(0n, "")
    case N.Wakes{}:
      W.put_nat(1n, "")

def answer(q: Req) -> String:
  match q:
    case Req{by, t}:
      put_notice(N.notice(by, t))

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("job_notice: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("job_notice: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
