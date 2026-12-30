import Base
import ./wire.bend as W
import ./compactor.bend as C

type Req is Data:
  QOpen{tries: Nat}
  QStep{left: Nat, made: Nat, node: Nat, bl: Maybe<&2, Nat>, r: Rep}
  QAfter{p: C.Pend, o: C.Outcome}

type Rep is Data:
  RErr{}
  RSays{len: Nat}

def get_mnat.some(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match r:
    case W.Got{n, s}:
      W.Got{Some{n}, s}
    case W.Bad{}:
      W.Bad{}

def get_mnat.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n:
      get_mnat.some(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_mnat(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Nat>>:
  match r:
    case W.Got{t, s}:
      get_mnat.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_open(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{QOpen{t}, s}
    case W.Bad{}:
      W.Bad{}

def get_step.says(l: Nat, m: Nat, n: Nat, b: Maybe<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{len, s}:
      W.Got{QStep{l, m, n, b, RSays{len}}, s}
    case W.Bad{}:
      W.Bad{}

def get_step.rep(l: Nat, m: Nat, n: Nat, b: Maybe<&2, Nat>, t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      W.Got{QStep{l, m, n, b, RErr{}}, s}
    case 1n:
      get_step.says(l, m, n, b, W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_step.tag(l: Nat, m: Nat, n: Nat, b: Maybe<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_step.rep(l, m, n, b, t, s)
    case W.Bad{}:
      W.Bad{}

def get_step.kind(l: Nat, m: Nat, n: Nat, r: W.Dec<Maybe<&2, Nat>>) -> W.Dec<Req>:
  match r:
    case W.Got{b, s}:
      get_step.tag(l, m, n, b, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_step.node(l: Nat, m: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_step.kind(l, m, n, get_mnat(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_step.made(l: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{m, s}:
      get_step.node(l, m, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_step(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{l, s}:
      get_step.made(l, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_outcome(p: C.Pend, t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      W.Got{QAfter{p, C.Built{}}, s}
    case 1n:
      W.Got{QAfter{p, C.Failed{}}, s}
    case 2n:
      W.Got{QAfter{p, C.Disk{}}, s}
    case 3n:
      W.Got{QAfter{p, C.Stopped{}}, s}
    case 4n+q:
      W.Bad{}

def get_after.how(p: C.Pend, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_outcome(p, t, s)
    case W.Bad{}:
      W.Bad{}

def get_after.owed(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_after.how(C.Owed{n}, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_after.tag(t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      get_after.how(C.Made{}, W.get_nat(s))
    case 1n:
      get_after.owed(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_after(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_after.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req.tag(t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      get_open(W.get_nat(s))
    case 1n:
      get_step(W.get_nat(s))
    case 2n:
      get_after(W.get_nat(s))
    case 3n+p:
      W.Bad{}

def get_req.go(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_req.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.go(W.get_nat(s))

def put_fin(e: C.Fin, rest: String) -> String:
  match e:
    case C.Whole{t}:
      W.put_nat(0n, rest)
    case C.CutReply{t}:
      W.put_nat(1n, rest)
    case C.CutBest{t}:
      W.put_nat(2n, rest)
    case C.CutInput{t}:
      W.put_nat(3n, rest)
    case C.Errored{}:
      W.put_nat(4n, rest)

def put_best(b: Maybe<&2, List<&2, C.W>>, bl: Nat, rest: String) -> String:
  match b:
    case None{}:
      W.put_nat(0n, rest)
    case Some{t}:
      W.put_nat(1n, W.put_nat(bl, rest))

def put_next(n: C.Next) -> String:
  match n:
    case C.Ends{c, e}:
      W.put_nat(0n, W.put_nat(c, put_fin(e, "")))
    case C.Asks{st}:
      match st:
        case C.Lst{l, m, node, b, bl, i}:
          W.put_nat(1n, W.put_nat(l, W.put_nat(m, put_best(b, bl, ""))))

def put_pend(p: C.Pend) -> String:
  match p:
    case C.Made{}:
      W.put_nat(0n, "")
    case C.Owed{n}:
      W.put_nat(1n, W.put_nat(n, ""))

def best.of(m: Maybe<&2, Nat>) -> Maybe<&2, List<&2, C.W>>:
  match m:
    case None{}:
      None{}
    case Some{n}:
      Some{Nil{}}

def best.len(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{n}:
      n

def reply.says(len: Nat, p: Nat, made: Nat, +node: Nat, +bl: Maybe<&2, Nat>) -> C.Next:
  match len:
    case 0n:
      C.Ends{1n+made, C.end.of(best.of(bl), Nil{})}
    case 1n+k:
      +n = {1n+k : Nat}
      +b = best.of(bl)
      C.line.says(Nat.is_le(n, node), C.shorter(n, b, best.len(bl)), p, made, node, b, Nil{}, Nil{}, n)

def reply(left: Nat, made: Nat, +node: Nat, +bl: Maybe<&2, Nat>, r: Rep) -> C.Next:
  match left:
    case 0n:
      C.Ends{made, C.end.of(best.of(bl), Nil{})}
    case 1n+p:
      match r:
        case RErr{}:
          C.Ends{1n+made, C.Errored{}}
        case RSays{len}:
          reply.says(len, p, made, node, bl)

def answer(q: Req) -> String:
  match q:
    case QOpen{t}:
      put_next(C.line.open(t, 0n, Nil{}))
    case QStep{l, m, n, b, r}:
      put_next(reply(l, m, n, b, r))
    case QAfter{p, o}:
      put_pend(C.Pend.after(p, o))

def fail() -> String:
  W.err("compactor: malformed request")

def run.end(whole: Bool, q: Req) -> String:
  match whole:
    case True{}:
      answer(q)
    case False{}:
      fail()

def run(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, s}:
      run.end(W.end(s), q)
    case W.Bad{}:
      fail()

def ffi(input: String) -> String:
  run(get_req(input))
