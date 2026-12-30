import Base
import ./bits.bend as OBits
import ./node.bend as ONode
import ./info.bend as OInfo

def size.of(+ph: Nat, m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      ph
    case Some{s}:
      s

def line_size(+ph: Nat, +info: OInfo.Info, +n: ONode.Node) -> Nat:
  size.of(ph, OInfo.Info.get(info, n))

def view_size(+ph: Nat, +info: OInfo.Info, v: List<&2, ONode.Node>) -> Nat:
  match v:
    case Nil{}:
      0n
    case h <> t:
      Nat.add(line_size(ph, info, h), view_size(ph, info, t))

def over(+ph: Nat, +info: OInfo.Info, v: List<&2, ONode.Node>, +b: Nat) -> Bool:
  match v:
    case Nil{}:
      False{}
    case h <> t:
      +z = line_size(ph, info, h)
      Bool.or(Nat.is_gt(z, b), over(ph, info, t, Nat.sub(b, z)))

type Age is Data:
  Last{}
  First{}

def pair_end(+a: ONode.Node) -> List<&2, Bool>:
  match a:
    case ONode.Node{l, i}:
      OBits.Bits.shl(l, OBits.Bits.inc(OBits.Bits.inc(i)))

def pair_start(+a: ONode.Node) -> List<&2, Bool>:
  match a:
    case ONode.Node{l, i}:
      OBits.Bits.shl(l, i)

def more_due.cross(+u: List<&2, Bool>, +la: Nat, +lb: Nat, xa: List<&2, Bool>, xb: List<&2, Bool>) -> Bool:
  OBits.Bits.gt(OBits.Bits.add(OBits.Bits.shl(lb, u), OBits.Bits.shl(la, xb)), OBits.Bits.add(OBits.Bits.shl(la, u), OBits.Bits.shl(lb, xa)))

def more_due(m: Age, +t: List<&2, Bool>, +a: ONode.Node, +b: ONode.Node) -> Bool:
  match m:
    case Last{}:
      more_due.cross(OBits.Bits.inc(t), ONode.Node.lvl(a), ONode.Node.lvl(b), pair_end(a), pair_end(b))
    case First{}:
      more_due.cross(t, ONode.Node.lvl(a), ONode.Node.lvl(b), pair_start(a), pair_start(b))

def mergeable(+info: OInfo.Info, +a: ONode.Node, +b: ONode.Node) -> Bool:
  Bool.and(ONode.Node.sib(a, b), OInfo.Info.built(info, ONode.Node.parent(a)))

def pair.ok(+info: OInfo.Info, +a: ONode.Node, next: Maybe<&2, ONode.Node>) -> Bool:
  match next:
    case None{}:
      False{}
    case Some{b}:
      mergeable(info, a, b)

def best.vs(more: Bool, +a: ONode.Node, c: ONode.Node) -> ONode.Node:
  match more:
    case True{}:
      a
    case False{}:
      c

def best.take(+m: Age, +t: List<&2, Bool>, +a: ONode.Node, cur: Maybe<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  match cur:
    case None{}:
      Some{a}
    case Some{+c}:
      Some{best.vs(more_due(m, t, a, c), a, c)}

def best.pick(ok: Bool, +m: Age, +t: List<&2, Bool>, +a: ONode.Node, cur: Maybe<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  match ok:
    case False{}:
      cur
    case True{}:
      best.take(m, t, a, cur)

def best.pair(+m: Age, +t: List<&2, Bool>, +info: OInfo.Info, +a: ONode.Node, next: Maybe<&2, ONode.Node>, cur: Maybe<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  match next:
    case None{}:
      cur
    case Some{b}:
      best.pick(mergeable(info, a, b), m, t, a, cur)

def best.go(+m: Age, +t: List<&2, Bool>, +info: OInfo.Info, v: List<&2, ONode.Node>, cur: Maybe<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  match v:
    case Nil{}:
      cur
    case +a <> +rest:
      best.go(m, t, info, rest, best.pair(m, t, info, a, List.head(&2, ONode.Node, rest), cur))

def best(+m: Age, +t: List<&2, Bool>, +info: OInfo.Info, v: List<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  best.go(m, t, info, v, None{})

def merge.pick(hit: Bool, +x: ONode.Node, +y: ONode.Node, more: List<&2, ONode.Node>, rec: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match hit:
    case True{}:
      ONode.Node.parent(x) <> more
    case False{}:
      x <> rec

def merge.here(+info: OInfo.Info, +a: ONode.Node, +x: ONode.Node, rest: List<&2, ONode.Node>, rec: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  match rest:
    case Nil{}:
      [x]
    case +y <> more:
      merge.pick(Bool.and(ONode.Node.eq(x, a), mergeable(info, x, y)), x, y, more, rec)

def merge(+info: OInfo.Info, v: List<&2, ONode.Node>, +a: ONode.Node) -> List<&2, ONode.Node>:
  match v:
    case Nil{}:
      Nil{}
    case +x <> +rest:
      merge.here(info, a, x, rest, merge(info, rest, a))

def choose.if(over: Bool, +m: Age, +t: List<&2, Bool>, +info: OInfo.Info, v: List<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  match over:
    case False{}:
      None{}
    case True{}:
      best(m, t, info, v)

def choose(+m: Age, +t: List<&2, Bool>, +budget: Nat, +ph: Nat, +info: OInfo.Info, +v: List<&2, ONode.Node>) -> Maybe<&2, ONode.Node>:
  choose.if(over(ph, info, v, budget), m, t, info, v)

def fit.cons(n: ONode.Node, r: List<&2, ONode.Node> & List<&2, ONode.Node>) -> List<&2, ONode.Node> & List<&2, ONode.Node>:
  (ms, out) = r
  (n <> ms, out)

def fit.go(fuel: Nat, c: Maybe<&2, ONode.Node>, +m: Age, +t: List<&2, Bool>, +budget: Nat, +ph: Nat, +info: OInfo.Info, +v: List<&2, ONode.Node>) -> List<&2, ONode.Node> & List<&2, ONode.Node>:
  match fuel c:
    case 0n _:
      (Nil{}, v)
    case 1n+f None{}:
      (Nil{}, v)
    case 1n+f Some{+a}:
      +w = merge(info, v, a)
      fit.cons(ONode.Node.parent(a), fit.go(f, choose(m, t, budget, ph, info, w), m, t, budget, ph, info, w))

def fit(+m: Age, +t: List<&2, Bool>, +budget: Nat, +ph: Nat, +info: OInfo.Info, +v: List<&2, ONode.Node>) -> List<&2, ONode.Node> & List<&2, ONode.Node>:
  fit.go(List.length(&2, ONode.Node, v), choose(m, t, budget, ph, info, v), m, t, budget, ph, info, v)

def fit.view(+m: Age, +t: List<&2, Bool>, +budget: Nat, +ph: Nat, +info: OInfo.Info, +v: List<&2, ONode.Node>) -> List<&2, ONode.Node>:
  Pair.snd(List<&2, ONode.Node>, List<&2, ONode.Node>, fit(m, t, budget, ph, info, v))
