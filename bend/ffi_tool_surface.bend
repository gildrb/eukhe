import Base
import ./wire.bend as W
import ./tools.bend as Tl

type Req is Data:
  QBuild{params: List<&2, Nat>, version: Nat}
  QJoin{dyn: List<&2, Nat>, t: Nat}
  QQuit{dyn: List<&2, Nat>, t: Nat}
  QReach{dyn: List<&2, Nat>, t: Nat}

def get_ns(s: String) -> W.Dec<List<&2, Nat>>:
  W.get_list(~Nat, ~W.get_nat, s)

def get_build.version(ps: List<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{v, s}:
      W.Got{QBuild{ps, v}, s}
    case W.Bad{}:
      W.Bad{}

def get_build(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{ps, s}:
      get_build.version(ps, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_join.t(d: List<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{QJoin{d, t}, s}
    case W.Bad{}:
      W.Bad{}

def get_join(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{d, s}:
      get_join.t(d, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_quit.t(d: List<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{QQuit{d, t}, s}
    case W.Bad{}:
      W.Bad{}

def get_quit(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{d, s}:
      get_quit.t(d, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_reach.t(d: List<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{QReach{d, t}, s}
    case W.Bad{}:
      W.Bad{}

def get_reach(r: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{d, s}:
      get_reach.t(d, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.tag(t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      get_build(get_ns(s))
    case 1n:
      get_join(get_ns(s))
    case 2n:
      get_quit(get_ns(s))
    case 3n:
      get_reach(get_ns(s))
    case 4n+u:
      W.Bad{}

def get_req.go(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_req.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.go(W.get_nat(s))

def put_ns(xs: List<&2, Nat>, rest: String) -> String:
  W.put_list(~Nat, ~W.put_nat, xs, rest)

def put_schema(x: Tl.Schema) -> String:
  match x:
    case Tl.Schema{ps, v}:
      put_ns(ps, W.put_nat(v, ""))

def after(d: List<&2, Nat>, e: Tl.Ev) -> List<&2, Nat>:
  Tl.Sess.dyn(Tl.step(Tl.Sess{Nil{}, d, Nil{}}, e))

def answer(q: Req) -> String:
  match q:
    case QBuild{ps, v}:
      put_schema(Tl.build(Tl.Schema{ps, v}))
    case QJoin{d, t}:
      put_ns(after(d, Tl.Join{t}), "")
    case QQuit{d, t}:
      put_ns(after(d, Tl.Quit{t}), "")
    case QReach{d, t}:
      W.put_bool(Tl.dyn_call(Tl.Sess{Nil{}, d, Nil{}}, t), "")

def malformed() -> String:
  W.err("tool_surface: malformed request")

def run.end(whole: Bool, q: Req) -> String:
  match whole:
    case True{}:
      answer(q)
    case False{}:
      malformed()

def run(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, s}:
      run.end(W.end(s), q)
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  run(get_req(input))
