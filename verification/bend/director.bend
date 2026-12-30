import Base
import ./tree.bend as T

type Layer is Data:
  Layer{kind: Nat, budget: Nat}

type Verdict is Data:
  Defer{}
  Again{}
  Yield{}
  Stack{l: Layer}
  Unstack{}
  Abort{}
  Lead{}

type Out is Data:
  Cont{}
  Hand{}
  Failed{}

type Dec is Data:
  Dec{out: Out, stack: List<&2, Layer>}

def Dec.out(d: Dec) -> Out:
  match d:
    case Dec{o, s}:
      o

def Dec.stack(d: Dec) -> List<&2, Layer>:
  match d:
    case Dec{o, s}:
      s

def under(+l: Layer, d: Dec) -> Dec:
  match d:
    case Dec{o, s}:
      Dec{o, l <> s}

def spend(l: Layer, +rest: List<&2, Layer>) -> Dec:
  match l:
    case Layer{k, b}:
      match b:
        case 0n:
          Dec{Hand{}, Layer{k, 0n} <> rest}
        case 1n+c:
          Dec{Cont{}, Layer{k, c} <> rest}

def push.at(room: Bool, +l: Layer, +n: Layer, +rest: List<&2, Layer>) -> Dec:
  match room:
    case True{}:
      Dec{Cont{}, n <> l <> rest}
    case False{}:
      Dec{Failed{}, l <> rest}

def push(l: Layer, +n: Layer, +rest: List<&2, Layer>, +room: Bool) -> Dec:
  match l:
    case Layer{k, b}:
      match b:
        case 0n:
          Dec{Hand{}, Layer{k, 0n} <> rest}
        case 1n+c:
          push.at(room, Layer{k, c}, n, rest)

def lead(stay: Bool, +l: Layer, d: Dec) -> Dec:
  match stay:
    case True{}:
      under(l, d)
    case False{}:
      d

def decide.go(s: List<&2, Layer>, vs: List<&2, Verdict>, +room: Bool, +stay: Bool) -> Dec:
  match s:
    case Nil{}:
      Dec{Hand{}, Nil{}}
    case l <> +rest:
      match vs:
        case Nil{}:
          under(l, decide.go(rest, Nil{}, room, stay))
        case v <> vr:
          match v:
            case Defer{}:
              under(l, decide.go(rest, vr, room, stay))
            case Again{}:
              spend(l, rest)
            case Yield{}:
              Dec{Hand{}, l <> rest}
            case Stack{n}:
              push(l, n, rest, room)
            case Unstack{}:
              decide.go(rest, vr, room, stay)
            case Abort{}:
              Dec{Failed{}, l <> rest}
            case Lead{}:
              lead(stay, l, decide.go(rest, vr, room, stay))

def decide.as(+s: List<&2, Layer>, vs: List<&2, Verdict>, +cap: Nat, +stay: Bool) -> Dec:
  decide.go(s, vs, Nat.is_lt(List.length(&2, Layer, s), cap), stay)

def decide(+s: List<&2, Layer>, vs: List<&2, Verdict>, +cap: Nat) -> Dec:
  decide.as(s, vs, cap, False{})

type Loop is Data:
  Loop{left: Nat, stack: List<&2, Layer>, end: Maybe<&2, Out>}

def Loop.end(l: Loop) -> Maybe<&2, Out>:
  match l:
    case Loop{n, s, e}:
      e

def Loop.stack(l: Loop) -> List<&2, Layer>:
  match l:
    case Loop{n, s, e}:
      s

def kept(+s: List<&2, Layer>, vs: List<&2, Verdict>, +cap: Nat) -> List<&2, Layer>:
  Dec.stack(decide.as(s, vs, cap, True{}))

def go.on(n: Nat, t: List<&2, Layer>, +s: List<&2, Layer>, vs: List<&2, Verdict>, +cap: Nat) -> Loop:
  match n:
    case 0n:
      Loop{0n, kept(s, vs, cap), Some{Hand{}}}
    case 1n+m:
      Loop{m, t, None{}}

def settle(d: Dec, +n: Nat, +s: List<&2, Layer>, vs: List<&2, Verdict>, +cap: Nat) -> Loop:
  match d:
    case Dec{o, t}:
      match o:
        case Cont{}:
          go.on(n, t, s, vs, cap)
        case Hand{}:
          Loop{n, kept(s, vs, cap), Some{Hand{}}}
        case Failed{}:
          Loop{n, kept(s, vs, cap), Some{Failed{}}}

def tick(+cap: Nat, l: Loop, vs: List<&2, Verdict>) -> Loop:
  match l:
    case Loop{n, +s, e}:
      match e:
        case None{}:
          +w = vs
          settle(decide(s, w, cap), n, s, w, cap)
        case Some{x}:
          Loop{n, s, Some{x}}

def run(vss: List<&2, List<&2, Verdict>>, +cap: Nat, l: Loop) -> Loop:
  match vss:
    case Nil{}:
      l
    case vs <> rest:
      run(rest, cap, tick(cap, l, vs))

def ended(l: Loop) -> Bool:
  Maybe.is_some(&2, Out, Loop.end(l))

def kind.key(n: Nat) -> Nat:
  1n+Nat.double(n)

def kind.parent(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+m:
      1n+Nat.double(m)

def encode(s: List<&2, Layer>) -> List<&2, T.Ent>:
  match s:
    case Nil{}:
      Nil{}
    case l <> +rest:
      match l:
        case Layer{k, b}:
          +n = List.length(&2, Layer, rest)
          List.append(&2, T.Ent, encode(rest), [T.Ent{kind.key(n), kind.parent(n), k}, T.Ent{1n+kind.key(n), kind.key(n), b}])

def decode.go(t: List<&2, T.Ent>, acc: List<&2, Layer>) -> List<&2, Layer>:
  match t:
    case Nil{}:
      acc
    case a <> rest:
      match rest:
        case Nil{}:
          acc
        case b <> more:
          decode.go(more, Layer{T.Ent.v(a), T.Ent.v(b)} <> acc)

def decode(t: List<&2, T.Ent>) -> List<&2, Layer>:
  decode.go(t, Nil{})
