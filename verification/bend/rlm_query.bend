import Base

type Refusal is Data:
  OverBudget{total: Nat, left: Nat, budget: Nat}
  Full{cap: Nat}

type Plan is Data:
  Waves{waves: List<&2, Nat>}
  Refused{refusal: Refusal}

type Trim is Data:
  Fits{}
  CutAt{bytes: Nat}

def total.go(xs: List<&2, Nat>, acc: Nat) -> Nat:
  match xs:
    case Nil{}:
      acc
    case Con{x, t}:
      total.go(t, Nat.add(acc, x))

def total(xs: List<&2, Nat>) -> Nat:
  total.go(xs, 0n)

def past(xs: List<&2, Nat>, +l: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{+x, t}:
      Bool.or(Nat.is_lt(l, x), past(t, Nat.sub(l, x)))

def over(b: Nat, +u: Nat, sizes: List<&2, Nat>) -> Bool:
  match b:
    case 0n:
      False{}
    case 1n+k:
      past(u <> sizes, 1n+k)

def width.of(le: Bool, +w: Nat, +room: Nat) -> Nat:
  match le:
    case True{}:
      w
    case False{}:
      room

def width(w: Nat, +room: Nat) -> Nat:
  match w:
    case 0n:
      room
    case 1n++p:
      width.of(Nat.is_le(1n+p, room), 1n+p, room)

def waves.last(r: Nat) -> List<&2, Nat>:
  match r:
    case 0n:
      Nil{}
    case 1n+p:
      [1n+p]

def waves.go(n: Nat, m: Nat, +r: Nat) -> List<&2, Nat>:
  match n:
    case 0n:
      waves.last(r)
    case 1n+np:
      match m:
        case 0n:
          (1n+r) <> waves.go(np, r, 0n)
        case 1n+mp:
          waves.go(np, mp, 1n+r)

def waves(n: Nat, k: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      waves.last(n)
    case 1n+bp:
      waves.go(n, bp, 0n)

def plan.full(full: Bool, +c: Nat, +r: Nat, +w: Nat, +n: Nat) -> Plan:
  match full:
    case True{}:
      Refused{Full{c}}
    case False{}:
      Waves{waves(n, width(w, Nat.sub(c, r)))}

def plan.budget(over: Bool, +r: Nat, +c: Nat, +w: Nat, +b: Nat, +u: Nat, +sizes: List<&2, Nat>) -> Plan:
  match over:
    case True{}:
      Refused{OverBudget{total(sizes), Nat.sub(b, u), b}}
    case False{}:
      plan.full(Nat.is_le(c, r), c, r, w, List.length(&2, Nat, sizes))

def plan(+r: Nat, +c: Nat, +w: Nat, +b: Nat, +u: Nat, +sizes: List<&2, Nat>) -> Plan:
  plan.budget(over(b, u, sizes), r, c, w, b, u, sizes)

def text(f: Refusal) -> String:
  match f:
    case OverBudget{t, l, b}:
      "rlm.query needs " ++ Nat.show(t) ++ " bytes of input; the session's query budget has " ++ Nat.show(l) ++ " of " ++ Nat.show(b) ++ " bytes left (rlm.queryBudgetBytes)"
    case Full{c}:
      "rlm.query concurrency limit " ++ Nat.show(c) ++ " is already full"

def bytes.of(a: Bool, b: Bool, c: Bool) -> Nat:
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

def bytes(c: Char) -> Nat:
  match c:
    case Chr{+x}:
      bytes.of(U32.is_lt(x, 128), U32.is_lt(x, 2048), U32.is_lt(x, 65536))

def cut.last(fit: Bool, at: Nat) -> Trim:
  match fit:
    case True{}:
      Fits{}
    case False{}:
      CutAt{at}

def cut.go(s: String, fit: Bool, +w: Nat, +room: Nat, +at: Nat) -> Trim:
  match s:
    case SNil{}:
      cut.last(fit, at)
    case SCon{c, r}:
      match fit:
        case True{}:
          +v = bytes(c)
          +left = Nat.sub(room, w)
          cut.go(r, Nat.is_le(v, left), v, left, Nat.add(at, w))
        case False{}:
          CutAt{at}

def cut(+m: Nat, t: String) -> Trim:
  match t:
    case SNil{}:
      Fits{}
    case SCon{c, r}:
      +v = bytes(c)
      cut.go(r, Nat.is_le(v, m), v, m, 0n)
