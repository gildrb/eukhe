import Base
import ./wire.bend as W
import ./infer_threshold.bend as M

type Req is Data:
  Req{on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, full: Nat, xs: List<&2, Nat>, cuts: List<&2, Nat>}

def get_z.up(d: W.Dec<Nat>) -> W.Dec<M.Z>:
  match d:
    case W.Got{n, s}:
      W.Got{M.Up{n}, s}
    case W.Bad{}:
      W.Bad{}

def get_z.down(d: W.Dec<Nat>) -> W.Dec<M.Z>:
  match d:
    case W.Got{n, s}:
      W.Got{M.Down{n}, s}
    case W.Bad{}:
      W.Bad{}

def get_z.tag(t: Nat, s: String) -> W.Dec<M.Z>:
  match t:
    case 0n:
      get_z.up(W.get_nat(s))
    case 1n:
      get_z.down(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_z(d: W.Dec<Nat>) -> W.Dec<M.Z>:
  match d:
    case W.Got{t, s}:
      get_z.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req.cuts(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, full: Nat, xs: List<&2, Nat>, d: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match d:
    case W.Got{cuts, s}:
      W.Got{Req{on, t, last, w, r, m, keep, full, xs, cuts}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.sizes(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, full: Nat, d: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match d:
    case W.Got{xs, s}:
      get_req.cuts(on, t, last, w, r, m, keep, full, xs, W.get_list(~Nat, ~W.get_nat, s))
    case W.Bad{}:
      W.Bad{}

def get_req.full(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{full, s}:
      get_req.sizes(on, t, last, w, r, m, keep, full, W.get_list(~Nat, ~W.get_nat, s))
    case W.Bad{}:
      W.Bad{}

def get_req.keep(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{keep, s}:
      get_req.full(on, t, last, w, r, m, keep, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.margin(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, d: W.Dec<M.Z>) -> W.Dec<Req>:
  match d:
    case W.Got{m, s}:
      get_req.keep(on, t, last, w, r, m, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.reserve(on: Bool, t: Nat, last: Nat, w: Nat, d: W.Dec<M.Z>) -> W.Dec<Req>:
  match d:
    case W.Got{r, s}:
      get_req.margin(on, t, last, w, r, get_z(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_req.window(on: Bool, t: Nat, last: Nat, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{w, s}:
      get_req.reserve(on, t, last, w, get_z(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_req.last(on: Bool, t: Nat, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{last, s}:
      get_req.window(on, t, last, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.tokens(on: Bool, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{t, s}:
      get_req.last(on, t, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.go(d: W.Dec<Bool>) -> W.Dec<Req>:
  match d:
    case W.Got{on, s}:
      get_req.tokens(on, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.go(W.get_bool(s))

def put_over(o: M.Over, rest: String) -> String:
  match o:
    case M.Under{}:
      W.put_nat(0n, rest)
    case M.Early{}:
      W.put_nat(1n, rest)
    case M.Blocks{}:
      W.put_nat(2n, rest)

def put_cut(c: Maybe<&2, Nat>) -> String:
  match c:
    case None{}:
      W.put_nat(0n, "")
    case Some{k}:
      W.put_nat(1n, W.put_nat(k, ""))

def put_plan(p: M.Plan) -> String:
  match p:
    case M.Plan{o, c}:
      put_over(o, put_cut(c))

def answer(q: Req) -> String:
  match q:
    case Req{on, t, last, w, r, m, keep, full, xs, cuts}:
      put_plan(M.plan(on, t, last, w, r, m, keep, full, xs, cuts))

def fail() -> String:
  W.err("infer_threshold: malformed request")

def run.end(whole: Bool, q: Req) -> String:
  match whole:
    case True{}:
      answer(q)
    case False{}:
      fail()

def run(d: W.Dec<Req>) -> String:
  match d:
    case W.Got{q, s}:
      run.end(W.end(s), q)
    case W.Bad{}:
      fail()

def ffi(input: String) -> String:
  run(get_req(input))
