import Base
import ./wire.bend as W
import ./budget.bend as B
import ./ffi_budget.bend as FBg
import ./budget_share.bend as Bs

type Req is Data:
  Req{n: Nat, use: B.Use, base: B.Ask, keep: B.Ask, want: B.Ask, less: List<&2, B.Ask>, free: B.Amt, now: Nat, until: Nat}

def get_req.until(n: Nat, u: B.Use, base: B.Ask, keep: B.Ask, want: B.Ask, less: List<&2, B.Ask>, free: B.Amt, now: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{until, s}:
      W.Got{Req{n, u, base, keep, want, less, free, now, until}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.now(n: Nat, u: B.Use, base: B.Ask, keep: B.Ask, want: B.Ask, less: List<&2, B.Ask>, free: B.Amt, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{now, s}:
      get_req.until(n, u, base, keep, want, less, free, now, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.free(n: Nat, u: B.Use, base: B.Ask, keep: B.Ask, want: B.Ask, less: List<&2, B.Ask>, r: W.Dec<B.Amt>) -> W.Dec<Req>:
  match r:
    case W.Got{free, s}:
      get_req.now(n, u, base, keep, want, less, free, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.less(n: Nat, u: B.Use, base: B.Ask, keep: B.Ask, want: B.Ask, r: W.Dec<List<&2, B.Ask>>) -> W.Dec<Req>:
  match r:
    case W.Got{less, s}:
      get_req.free(n, u, base, keep, want, less, FBg.get_amt(s))
    case W.Bad{}:
      W.Bad{}

def get_req.want(n: Nat, u: B.Use, base: B.Ask, keep: B.Ask, r: W.Dec<B.Ask>) -> W.Dec<Req>:
  match r:
    case W.Got{want, s}:
      get_req.less(n, u, base, keep, want, W.get_list(~B.Ask, ~FBg.get_ask, s))
    case W.Bad{}:
      W.Bad{}

def get_req.keep(n: Nat, u: B.Use, base: B.Ask, r: W.Dec<B.Ask>) -> W.Dec<Req>:
  match r:
    case W.Got{keep, s}:
      get_req.want(n, u, base, keep, FBg.get_ask(s))
    case W.Bad{}:
      W.Bad{}

def get_req.base(n: Nat, u: B.Use, r: W.Dec<B.Ask>) -> W.Dec<Req>:
  match r:
    case W.Got{base, s}:
      get_req.keep(n, u, base, FBg.get_ask(s))
    case W.Bad{}:
      W.Bad{}

def get_req.use(t: Nat, n: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      get_req.base(n, B.Work{}, FBg.get_ask(s))
    case 1n+a:
      match a:
        case 0n:
          get_req.base(n, B.Final{}, FBg.get_ask(s))
        case 1n+b:
          match b:
            case 0n:
              get_req.base(n, B.Side{}, FBg.get_ask(s))
            case 1n+c:
              W.Bad{}

def get_req.tag(n: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_req.use(t, n, s)
    case W.Bad{}:
      W.Bad{}

def get_req.n(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_req.tag(n, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.n(W.get_nat(s))

def answer(q: Req) -> Nat:
  match q:
    case Req{n, u, base, keep, want, less, free, now, until}:
      Bs.start(n, u, base, keep, want, less, free, now, until)

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      W.put_nat(answer(q), "")
    case False{}:
      W.err("budget_share: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("budget_share: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
