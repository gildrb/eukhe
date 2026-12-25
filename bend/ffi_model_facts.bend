import Base
import ./wire.bend as W
import ./infer.bend as If
import ./facts.bend as Fx

type Req is Data:
  QFlag{a: If.Ans, d: Bool}
  QAdaptive{c: Maybe<&2, Bool>, a: If.Ans}
  QEffort{m: Fx.EMap, l: Fx.ELv}
  QPrice{rows: List<&2, Fx.PRow>, m: Nat, t: Nat}
  QReasoning{s: Maybe<&2, Fx.Shape>, e: Maybe<&2, Maybe<&2, Nat>>, l: Fx.ELv}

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

def get_ans.known(r: W.Dec<Nat>) -> W.Dec<If.Ans>:
  match r:
    case W.Got{v, s}:
      W.Got{If.Known{v}, s}
    case W.Bad{}:
      W.Bad{}

def get_ans.tag(t: Nat, s: String) -> W.Dec<If.Ans>:
  match t:
    case 0n:
      get_ans.known(W.get_nat(s))
    case 1n:
      W.Got{If.Unknown{}, s}
    case 2n+p:
      W.Bad{}

def get_ans(r: W.Dec<Nat>) -> W.Dec<If.Ans>:
  match r:
    case W.Got{t, s}:
      get_ans.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_mbool.some(r: W.Dec<Bool>) -> W.Dec<Maybe<&2, Bool>>:
  match r:
    case W.Got{b, s}:
      W.Got{Some{b}, s}
    case W.Bad{}:
      W.Bad{}

def get_mbool.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Bool>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n:
      get_mbool.some(W.get_bool(s))
    case 2n+p:
      W.Bad{}

def get_mbool(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Bool>>:
  match r:
    case W.Got{t, s}:
      get_mbool.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_ent.val(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Maybe<&2, Nat>>>:
  match r:
    case W.Got{v, s}:
      W.Got{Some{Some{v}}, s}
    case W.Bad{}:
      W.Bad{}

def get_ent.in(t: Nat, s: String) -> W.Dec<Maybe<&2, Maybe<&2, Nat>>>:
  match t:
    case 0n:
      W.Got{Some{None{}}, s}
    case 1n:
      get_ent.val(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_ent.inner(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Maybe<&2, Nat>>>:
  match r:
    case W.Got{t, s}:
      get_ent.in(t, s)
    case W.Bad{}:
      W.Bad{}

def get_ent.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Maybe<&2, Nat>>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n:
      get_ent.inner(W.get_nat(s))
    case 2n+p:
      W.Bad{}

def get_ent(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Maybe<&2, Nat>>>:
  match r:
    case W.Got{t, s}:
      get_ent.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_elv.tag(t: Nat, s: String) -> W.Dec<Fx.ELv>:
  match t:
    case 0n:
      W.Got{Fx.EMinimal{}, s}
    case 1n:
      W.Got{Fx.ELow{}, s}
    case 2n:
      W.Got{Fx.EMedium{}, s}
    case 3n:
      W.Got{Fx.EHigh{}, s}
    case 4n:
      W.Got{Fx.EXhigh{}, s}
    case 5n:
      W.Got{Fx.EMax{}, s}
    case 6n+p:
      W.Bad{}

def get_elv(r: W.Dec<Nat>) -> W.Dec<Fx.ELv>:
  match r:
    case W.Got{t, s}:
      get_elv.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_flag.d(a: If.Ans, r: W.Dec<Bool>) -> W.Dec<Req>:
  match r:
    case W.Got{d, s}:
      W.Got{QFlag{a, d}, s}
    case W.Bad{}:
      W.Bad{}

def get_flag(r: W.Dec<If.Ans>) -> W.Dec<Req>:
  match r:
    case W.Got{a, s}:
      get_flag.d(a, W.get_bool(s))
    case W.Bad{}:
      W.Bad{}

def get_adaptive.a(c: Maybe<&2, Bool>, r: W.Dec<If.Ans>) -> W.Dec<Req>:
  match r:
    case W.Got{a, s}:
      W.Got{QAdaptive{c, a}, s}
    case W.Bad{}:
      W.Bad{}

def get_adaptive(r: W.Dec<Maybe<&2, Bool>>) -> W.Dec<Req>:
  match r:
    case W.Got{c, s}:
      get_adaptive.a(c, get_ans(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort.l(mi: Maybe<&2, Maybe<&2, Nat>>, lo: Maybe<&2, Maybe<&2, Nat>>, me: Maybe<&2, Maybe<&2, Nat>>, hi: Maybe<&2, Maybe<&2, Nat>>, xh: Maybe<&2, Maybe<&2, Nat>>, mx: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Fx.ELv>) -> W.Dec<Req>:
  match r:
    case W.Got{l, s}:
      W.Got{QEffort{Fx.EMap{mi, lo, me, hi, xh, mx}, l}, s}
    case W.Bad{}:
      W.Bad{}

def get_effort.mx(mi: Maybe<&2, Maybe<&2, Nat>>, lo: Maybe<&2, Maybe<&2, Nat>>, me: Maybe<&2, Maybe<&2, Nat>>, hi: Maybe<&2, Maybe<&2, Nat>>, xh: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{mx, s}:
      get_effort.l(mi, lo, me, hi, xh, mx, get_elv(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort.xh(mi: Maybe<&2, Maybe<&2, Nat>>, lo: Maybe<&2, Maybe<&2, Nat>>, me: Maybe<&2, Maybe<&2, Nat>>, hi: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{xh, s}:
      get_effort.mx(mi, lo, me, hi, xh, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort.hi(mi: Maybe<&2, Maybe<&2, Nat>>, lo: Maybe<&2, Maybe<&2, Nat>>, me: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{hi, s}:
      get_effort.xh(mi, lo, me, hi, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort.me(mi: Maybe<&2, Maybe<&2, Nat>>, lo: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{me, s}:
      get_effort.hi(mi, lo, me, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort.lo(mi: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{lo, s}:
      get_effort.me(mi, lo, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_effort(r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{mi, s}:
      get_effort.lo(mi, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_row.k(m: Maybe<&2, Nat>, t: Nat, r: W.Dec<Nat>) -> W.Dec<Fx.PRow>:
  match r:
    case W.Got{k, s}:
      W.Got{Fx.PRow{m, t, k}, s}
    case W.Bad{}:
      W.Bad{}

def get_row.t(m: Maybe<&2, Nat>, r: W.Dec<Nat>) -> W.Dec<Fx.PRow>:
  match r:
    case W.Got{t, s}:
      get_row.k(m, t, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_row.m(r: W.Dec<Maybe<&2, Nat>>) -> W.Dec<Fx.PRow>:
  match r:
    case W.Got{m, s}:
      get_row.t(m, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_row(s: String) -> W.Dec<Fx.PRow>:
  get_row.m(get_mnat(W.get_nat(s)))

def get_rows.cons(x: Fx.PRow, r: W.Dec<List<&2, Fx.PRow>>) -> W.Dec<List<&2, Fx.PRow>>:
  match r:
    case W.Got{xs, s}:
      W.Got{x <> xs, s}
    case W.Bad{}:
      W.Bad{}

def get_rows.go(n: Nat, cur: W.Dec<Fx.PRow>) -> W.Dec<List<&2, Fx.PRow>>:
  match n:
    case 0n:
      match cur:
        case W.Got{x, s}:
          W.Got{[x], s}
        case W.Bad{}:
          W.Bad{}
    case 1n+k:
      match cur:
        case W.Got{x, s}:
          get_rows.cons(x, get_rows.go(k, get_row(s)))
        case W.Bad{}:
          W.Bad{}

def get_rows.count(n: Nat, s: String) -> W.Dec<List<&2, Fx.PRow>>:
  match n:
    case 0n:
      W.Got{Nil{}, s}
    case 1n+k:
      get_rows.go(k, get_row(s))

def get_rows(r: W.Dec<Nat>) -> W.Dec<List<&2, Fx.PRow>>:
  match r:
    case W.Got{n, s}:
      get_rows.count(n, s)
    case W.Bad{}:
      W.Bad{}

def get_price.t(rows: List<&2, Fx.PRow>, m: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      W.Got{QPrice{rows, m, t}, s}
    case W.Bad{}:
      W.Bad{}

def get_price.m(rows: List<&2, Fx.PRow>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{m, s}:
      get_price.t(rows, m, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_price(r: W.Dec<List<&2, Fx.PRow>>) -> W.Dec<Req>:
  match r:
    case W.Got{rows, s}:
      get_price.m(rows, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_shape.tag(t: Nat, s: String) -> W.Dec<Maybe<&2, Fx.Shape>>:
  match t:
    case 0n:
      W.Got{None{}, s}
    case 1n:
      W.Got{Some{Fx.SClaude{}}, s}
    case 2n:
      W.Got{Some{Fx.SGpt{}}, s}
    case 3n+p:
      W.Bad{}

def get_shape(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, Fx.Shape>>:
  match r:
    case W.Got{t, s}:
      get_shape.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_reasoning.l(x: Maybe<&2, Fx.Shape>, e: Maybe<&2, Maybe<&2, Nat>>, r: W.Dec<Fx.ELv>) -> W.Dec<Req>:
  match r:
    case W.Got{l, s}:
      W.Got{QReasoning{x, e, l}, s}
    case W.Bad{}:
      W.Bad{}

def get_reasoning.e(x: Maybe<&2, Fx.Shape>, r: W.Dec<Maybe<&2, Maybe<&2, Nat>>>) -> W.Dec<Req>:
  match r:
    case W.Got{e, s}:
      get_reasoning.l(x, e, get_elv(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_reasoning(r: W.Dec<Maybe<&2, Fx.Shape>>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      get_reasoning.e(x, get_ent(W.get_nat(s)))
    case W.Bad{}:
      W.Bad{}

def get_req.tag(t: Nat, s: String) -> W.Dec<Req>:
  match t:
    case 0n:
      get_flag(get_ans(W.get_nat(s)))
    case 1n:
      get_adaptive(get_mbool(W.get_nat(s)))
    case 2n:
      get_effort(get_ent(W.get_nat(s)))
    case 3n:
      get_price(get_rows(W.get_nat(s)))
    case 4n:
      get_reasoning(get_shape(W.get_nat(s)))
    case 5n+p:
      W.Bad{}

def get_req.go(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_req.tag(t, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.go(W.get_nat(s))

def put_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{k}:
      W.put_nat(1n, W.put_nat(k, ""))

def put_rfields(f: Fx.RFields) -> String:
  match f:
    case Fx.RThinking{}:
      W.put_nat(1n, "")
    case Fx.RNested{e}:
      W.put_nat(2n, W.put_nat(e, ""))

def answer(q: Req) -> String:
  match q:
    case QFlag{a, d}:
      W.put_bool(Fx.flag(a, d), "")
    case QAdaptive{c, a}:
      W.put_bool(Fx.adaptive(c, a), "")
    case QEffort{m, l}:
      W.put_nat(Fx.effort(m, l), "")
    case QPrice{rows, m, t}:
      put_mnat(Fx.price(rows, m, t))
    case QReasoning{x, e, l}:
      put_rfields(Fx.reasoning(x, e, l))

def fail() -> String:
  W.err("model facts: malformed request")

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
