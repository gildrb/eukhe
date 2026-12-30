import Base
import ./wire.bend as W
import ./kernel_local.bend as M

def get_plan.env(uv: Bool, python: Bool, r: W.Dec<Bool>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{e, s}:
      W.Got{M.AskPlan{uv, python, e}, s}
    case W.Bad{}:
      W.Bad{}

def get_plan.python(uv: Bool, r: W.Dec<Bool>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{p, s}:
      get_plan.env(uv, p, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_plan.uv(r: W.Dec<Bool>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{u, s}:
      get_plan.python(u, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_kind.tag(t: Nat, s: String) -> W.Dec<M.FileKind>:
  match t:
    case 0n:
      W.Got{M.Cand{}, s}
    case 1n:
      W.Got{M.Aside{}, s}
    case 2n:
      W.Got{M.Foreign{}, s}
    case 3n+p:
      W.Bad{}

def get_kind.go(r: W.Dec<Nat>) -> W.Dec<M.FileKind>:
  match r:
    case W.Got{t, s}:
      get_kind.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def owner(alive: Bool) -> M.Owner:
  match alive:
    case True{}:
      M.Alive{}
    case False{}:
      M.Dead{}

def get_left.owner(k: M.FileKind, r: W.Dec<Bool>) -> W.Dec<M.Left>:
  match r:
    case W.Got{b, s}:
      W.Got{M.Left{k, owner(b)}, s}
    case W.Bad{}:
      W.Bad{}

def get_left.go(r: W.Dec<M.FileKind>) -> W.Dec<M.Left>:
  match r:
    case W.Got{k, s}:
      get_left.owner(k, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_left(s: String) -> W.Dec<M.Left>:
  get_left.go(get_kind.go(W.get_nat(s)))

def get_lefts.cons(l: M.Left, r: W.Dec<List<&2, M.Left>>) -> W.Dec<List<&2, M.Left>>:
  match r:
    case W.Got{ls, s}:
      W.Got{l <> ls, s}
    case W.Bad{}:
      W.Bad{}

def get_lefts.go(n: Nat, cur: W.Dec<M.Left>) -> W.Dec<List<&2, M.Left>>:
  match n:
    case 0n:
      match cur:
        case W.Got{l, s}:
          W.Got{[l], s}
        case W.Bad{}:
          W.Bad{}
    case 1n+m:
      match cur:
        case W.Got{l, s}:
          get_lefts.cons(l, get_lefts.go(m, get_left(s)))
        case W.Bad{}:
          W.Bad{}

def get_sweep.files(r: W.Dec<List<&2, M.Left>>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{ls, s}:
      W.Got{M.AskSweep{ls}, s}
    case W.Bad{}:
      W.Bad{}

def get_sweep(r: W.Dec<Nat>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{n, s}:
      match n:
        case 0n:
          W.Got{M.AskSweep{Nil{}}, s}
        case 1n+m:
          get_sweep.files(get_lefts.go(m, get_left(s)))
    case W.Bad{}:
      W.Bad{}

def get_age.some(r: W.Dec<Nat>) -> W.Dec<M.Seen>:
  match r:
    case W.Got{a, s}:
      W.Got{M.NoOwner{Some{a}}, s}
    case W.Bad{}:
      W.Bad{}

def get_age.tag(t: Nat, s: String) -> W.Dec<M.Seen>:
  match t:
    case 0n:
      W.Got{M.NoOwner{None{}}, s}
    case 1n:
      get_age.some(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_age.go(r: W.Dec<Nat>) -> W.Dec<M.Seen>:
  match r:
    case W.Got{t, s}:
      get_age.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_owner(r: W.Dec<Bool>) -> W.Dec<M.Seen>:
  match r:
    case W.Got{b, s}:
      W.Got{M.Owner{b}, s}
    case W.Bad{}:
      W.Bad{}

def get_seen.tag(t: Nat, s: String) -> W.Dec<M.Seen>:
  match t:
    case 0n:
      W.Got{M.Linked{}, s}
    case 1n:
      W.Got{M.Vanished{}, s}
    case 2n:
      get_owner(W.get_bool(s))
    case 3n:
      get_age.go(W.get_nat(s))
    case 4n+p:
      W.Bad{}

def get_seen.go(r: W.Dec<Nat>) -> W.Dec<M.Seen>:
  match r:
    case W.Got{t, s}:
      get_seen.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_lock(r: W.Dec<M.Seen>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{x, s}:
      W.Got{M.AskLock{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_ask.tag(t: Nat, s: String) -> W.Dec<M.Ask>:
  match t:
    case 0n:
      get_plan.uv(W.get_bool(s))
    case 1n:
      get_sweep(W.get_nat(s))
    case 2n:
      get_lock(get_seen.go(W.get_nat(s)))
    case 3n+p:
      W.Bad{}

def get_ask.go(r: W.Dec<Nat>) -> W.Dec<M.Ask>:
  match r:
    case W.Got{t, s}:
      get_ask.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_ask(s: String) -> W.Dec<M.Ask>:
  get_ask.go(W.get_nat(s))

def put_act(a: M.Act, rest: String) -> String:
  match a:
    case M.FetchUv{h}:
      W.put_nat(0n, W.put_bool(h, rest))
    case M.FetchPython{h}:
      W.put_nat(1n, W.put_bool(h, rest))
    case M.MakeEnv{}:
      W.put_nat(2n, rest)
    case M.Run{}:
      W.put_nat(3n, rest)

def put_acts.items(xs: List<&2, M.Act>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      put_act(x, put_acts.items(t, rest))

def put_acts(+xs: List<&2, M.Act>, rest: String) -> String:
  W.put_nat(List.length(&2, M.Act, xs), put_acts.items(xs, rest))

def put_bools.items(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      W.put_bool(x, put_bools.items(t, rest))

def put_bools(+xs: List<&2, Bool>, rest: String) -> String:
  W.put_nat(List.length(&2, Bool, xs), put_bools.items(xs, rest))

def put_end(e: M.End, rest: String) -> String:
  match e:
    case M.Got{}:
      W.put_nat(0n, rest)
    case M.Busy{}:
      W.put_nat(1n, rest)
    case M.Freed{}:
      W.put_nat(2n, rest)
    case M.Crash{}:
      W.put_nat(3n, rest)

def answer(a: M.Ask) -> String:
  match a:
    case M.AskPlan{uv, python, env}:
      put_acts(M.plan(uv, python, env), "")
    case M.AskSweep{ls}:
      put_bools(M.keeps(ls), "")
    case M.AskLock{x}:
      put_end(M.attempt(M.lock.of(x)), "")

def fail() -> String:
  W.err("kernel_local: malformed request")

def run.end(whole: Bool, a: M.Ask) -> String:
  match whole:
    case True{}:
      answer(a)
    case False{}:
      fail()

def run(r: W.Dec<M.Ask>) -> String:
  match r:
    case W.Got{a, s}:
      run.end(W.end(s), a)
    case W.Bad{}:
      fail()

def ffi(input: String) -> String:
  run(get_ask(input))
