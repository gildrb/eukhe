import Base
import ./skill_load.bend as Sl

def ne.of(b: Bool) -> Nat:
  match b:
    case True{}:
      0n
    case False{}:
      1n

def ne(a: Char, b: Char) -> Nat:
  ne.of(Char.is_eq(a, b))

def min.of(b: Bool, x: Nat, y: Nat) -> Nat:
  match b:
    case True{}:
      x
    case False{}:
      y

def min(+x: Nat, +y: Nat) -> Nat:
  min.of(Nat.is_le(x, y), x, y)

def head(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      x

def lens(b: String) -> List<&2, Nat>:
  match b:
    case SNil{}:
      [0n]
    case SCon{x, t}:
      +r = lens(t)
      Nat.add(1n, head(r)) <> r

def step(+c: Char, b: String, p: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case SNil{}:
      [Nat.add(1n, head(p))]
    case SCon{x, t}:
      match p:
        case Nil{}:
          []
        case p0 <> pt:
          +q = pt
          +r = step(c, t, q)
          min(min(Nat.add(1n, p0), Nat.add(1n, head(r))), Nat.add(head(q), ne(c, x))) <> r

def row(a: String, +b: String) -> List<&2, Nat>:
  match a:
    case SNil{}:
      lens(b)
    case SCon{c, t}:
      step(c, b, row(t, b))

def dist(a: String, b: String) -> Nat:
  head(row(a, b))

type Near is Data:
  Near{at: Nat, dist: Nat}

def near.keep(b: Bool, +d: Nat, n: Near) -> Near:
  match b:
    case True{}:
      match n:
        case Near{j, e}:
          Near{Nat.add(1n, j), e}
    case False{}:
      Near{0n, d}

def near.of(+d: Nat, m: Maybe<&2, Near>) -> Near:
  match m:
    case None{}:
      Near{0n, d}
    case Some{n}:
      match n:
        case Near{j, +e}:
          near.keep(Nat.is_lt(e, d), d, Near{j, e})

def nearest(+w: String, cs: List<&2, String>) -> Maybe<&2, Near>:
  match cs:
    case Nil{}:
      None{}
    case x <> t:
      Some{near.of(dist(w, x), nearest(w, t))}

def limit.of(small: Bool, +q: Nat) -> Nat:
  match small:
    case True{}:
      1n
    case False{}:
      min.of(Nat.is_le(2n, q), q, 2n)

def limit(+n: Nat) -> Nat:
  limit.of(Nat.is_le(n, 3n), Nat.div(n, 3n))

def within(b: Bool, j: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{j}
    case False{}:
      None{}

def pick(+w: String, m: Maybe<&2, Near>) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      None{}
    case Some{n}:
      match n:
        case Near{j, e}:
          within(Nat.is_le(e, limit(Sl.bytes(w, 0n))), j)

def suggest(+w: String, cs: List<&2, String>) -> Maybe<&2, Nat>:
  pick(w, nearest(w, cs))
