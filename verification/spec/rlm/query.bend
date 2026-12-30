import Base
import ../../bend/rlm_query.bend as Rq

def total(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case Con{x, t}:
      Nat.add(x, total(t))

def over_budget(+b: Nat, +u: Nat, +t: Nat) -> Bool:
  Bool.and(Nat.is_lt(0n, b), Nat.is_lt(b, Nat.add(u, t)))

def wave.of(any: Bool, +w: Nat, +room: Nat) -> Nat:
  match any:
    case True{}:
      room
    case False{}:
      Nat.min(w, room)

def wave(+w: Nat, +room: Nat) -> Nat:
  wave.of(Nat.is_eq(w, 0n), w, room)

def copies(d: Nat, +k: Nat) -> List<&2, Nat>:
  match d:
    case 0n:
      Nil{}
    case 1n+p:
      k <> copies(p, k)

def rest(n: Nat) -> List<&2, Nat>:
  match n:
    case 0n:
      Nil{}
    case 1n+p:
      [1n+p]

def waves(+n: Nat, +k: Nat) -> List<&2, Nat>:
  List.append(&2, Nat, copies(Nat.div(n, k), k), rest(Nat.mod(n, k)))

def plan.cap(full: Bool, +c: Nat, +r: Nat, +w: Nat, +n: Nat) -> Rq.Plan:
  match full:
    case True{}:
      Rq.Refused{Rq.Full{c}}
    case False{}:
      Rq.Waves{waves(n, wave(w, Nat.sub(c, r)))}

def plan.of(over: Bool, +r: Nat, +c: Nat, +w: Nat, +b: Nat, +u: Nat, +sizes: List<&2, Nat>) -> Rq.Plan:
  match over:
    case True{}:
      Rq.Refused{Rq.OverBudget{total(sizes), Nat.sub(b, u), b}}
    case False{}:
      plan.cap(Nat.is_le(c, r), c, r, w, List.length(&2, Nat, sizes))

def plan(+r: Nat, +c: Nat, +w: Nat, +b: Nat, +u: Nat, +sizes: List<&2, Nat>) -> Rq.Plan:
  plan.of(over_budget(b, u, total(sizes)), r, c, w, b, u, sizes)

def width.of(a: Bool, b: Bool, c: Bool) -> Nat:
  match a:
    case True{}:
      1n
    case False{}:
      match b:
        case True{}:
          2n
        case False{}:
          match c:
            case True{}:
              3n
            case False{}:
              4n

def width(c: Char) -> Nat:
  match c:
    case Chr{+x}:
      width.of(U32.is_lt(x, 128), U32.is_lt(x, 2048), U32.is_lt(x, 65536))

def utf8(t: String) -> Nat:
  match t:
    case SNil{}:
      0n
    case SCon{c, r}:
      Nat.add(width(c), utf8(r))

def heads(+c: Char, ps: List<&2, String>) -> List<&2, String>:
  match ps:
    case Nil{}:
      Nil{}
    case Con{p, q}:
      SCon{c, p} <> heads(c, q)

def prefixes(t: String) -> List<&2, String>:
  match t:
    case SNil{}:
      [""]
    case SCon{c, r}:
      "" <> heads(c, prefixes(r))

def longest.pick(ok: Bool, +n: Nat, +best: Nat) -> Nat:
  match ok:
    case True{}:
      n
    case False{}:
      best

def longest(+m: Nat, ps: List<&2, String>, +best: Nat) -> Nat:
  match ps:
    case Nil{}:
      best
    case Con{+p, q}:
      longest(m, q, longest.pick(Nat.is_le(utf8(p), m), utf8(p), best))

def cut.of(fits: Bool, +m: Nat, +t: String) -> Rq.Trim:
  match fits:
    case True{}:
      Rq.Fits{}
    case False{}:
      Rq.CutAt{longest(m, prefixes(t), 0n)}

def cut(+m: Nat, +t: String) -> Rq.Trim:
  cut.of(Nat.is_le(utf8(t), m), m, t)
