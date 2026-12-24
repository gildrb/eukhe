import Base
import ./wire.bend as W
import ./infer.bend as If

type P2<-A: Data, -B: Data> is Data:
  P2{fst: A, snd: B}

def seq.fin(~A: Data, ~B: Data, a: A, d: W.Dec<B>) -> W.Dec<P2<A, B>>:
  match d:
    case W.Got{b, r}:
      W.Got{P2{a, b}, r}
    case W.Bad{}:
      W.Bad{}

def seq(~A: Data, ~B: Data, ~get: String -> W.Dec<B>, d: W.Dec<A>) -> W.Dec<P2<A, B>>:
  match d:
    case W.Got{a, r}:
      seq.fin(~A, ~B, a, get(r))
    case W.Bad{}:
      W.Bad{}

def get_mnat.some(d: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match d:
    case W.Got{n, r}:
      W.Got{Some{n}, r}
    case W.Bad{}:
      W.Bad{}

def get_mnat.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n+p:
      match p:
        case 0n:
          get_mnat.some(W.get_nat(s))
        case 1n+q:
          W.Bad{}

def get_mnat.go(d: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match d:
    case W.Got{t, r}:
      get_mnat.tag(t, r)
    case W.Bad{}:
      W.Bad{}

def get_mnat(s: String) -> W.Dec<Maybe<&2, Nat>>:
  get_mnat.go(W.get_nat(s))

def get_tool.of(d: W.Dec<P2<Nat, Nat>>) -> W.Dec<If.ToolPrio>:
  match d:
    case W.Got{q, r}:
      P2{i, p} = q
      W.Got{If.ToolPrio{i, p}, r}
    case W.Bad{}:
      W.Bad{}

def get_tool(s: String) -> W.Dec<If.ToolPrio>:
  get_tool.of(seq(~Nat, ~Nat, ~W.get_nat, W.get_nat(s)))

def get_tools(s: String) -> W.Dec<List<&2, If.ToolPrio>>:
  W.get_list(~If.ToolPrio, ~get_tool, s)

def get_ids(s: String) -> W.Dec<List<&2, Nat>>:
  W.get_list(~Nat, ~W.get_nat, s)

type Req is Data:
  Req{cap: Maybe<&2, Nat>, tools: List<&2, If.ToolPrio>, need: List<&2, Nat>}

def get_req.of(d: W.Dec<P2<P2<Maybe<&2, Nat>, List<&2, If.ToolPrio>>, List<&2, Nat>>>) -> W.Dec<Req>:
  match d:
    case W.Got{q, r}:
      P2{q2, need} = q
      P2{cap, ts} = q2
      W.Got{Req{cap, ts, need}, r}
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.of(seq(~P2<Maybe<&2, Nat>, List<&2, If.ToolPrio>>, ~List<&2, Nat>, ~get_ids, seq(~Maybe<&2, Nat>, ~List<&2, If.ToolPrio>, ~get_tools, get_mnat(s))))

def put_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      W.put_nat(0n, rest)
    case Some{n}:
      W.put_nat(1n, W.put_nat(n, rest))

def put_tool(t: If.ToolPrio, rest: String) -> String:
  match t:
    case If.ToolPrio{i, p}:
      W.put_nat(i, W.put_nat(p, rest))

def put_req(q: Req, rest: String) -> String:
  match q:
    case Req{cap, ts, need}:
      put_mnat(cap, W.put_list(~If.ToolPrio, ~put_tool, ts, W.put_list(~Nat, ~W.put_nat, need, rest)))

def put_plan(p: If.Plan, rest: String) -> String:
  match p:
    case If.Fits{ls}:
      W.put_nat(0n, W.put_list(~Nat, ~W.put_nat, ls, rest))
    case If.Over{i}:
      W.put_nat(1n, W.put_nat(i, rest))

def answer(q: Req) -> String:
  match q:
    case Req{cap, +ts, +need}:
      put_plan(If.plan(cap, ts, need), "")

def ffi.done(whole: Bool, q: Req) -> String:
  match whole:
    case True{}:
      answer(q)
    case False{}:
      W.err("strict plan request: input left over")

def ffi.go(d: W.Dec<Req>) -> String:
  match d:
    case W.Got{q, r}:
      ffi.done(W.end(r), q)
    case W.Bad{}:
      W.err("strict plan request: malformed")

def ffi(input: String) -> String:
  ffi.go(get_req(input))
