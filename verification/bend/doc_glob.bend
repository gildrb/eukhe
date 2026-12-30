import Base

def most() -> Nat:
  200n

def size(lim: Maybe<&2, Nat>) -> Nat:
  match lim:
    case None{}:
      most()
    case Some{l}:
      Nat.min(l, most())

def keep(+s: Nat, +k: Nat) -> Nat:
  1n+Nat.add(s, k)

type It is Data:
  It{m: Nat, p: String, h: Nat}

def code(c: Char) -> Nat:
  match c:
    case Chr{x}:
      U32.to_nat(x)

def hash.go(s: String, acc: Nat) -> Nat:
  match s:
    case SNil{}:
      acc
    case SCon{c, t}:
      hash.go(t, Nat.mod(Nat.add(Nat.mul(acc, 31n), code(c)), 63001n))

def hash(s: String) -> Nat:
  hash.go(s, 0n)

def it(m: Nat, +p: String) -> It:
  It{m, p, hash(p)}

def cmp.end(c: Cmp, d: Cmp) -> Cmp:
  match c:
    case LT{}:
      LT{}
    case EQ{}:
      d
    case GT{}:
      GT{}

def cmp.go(a: String, b: String, c: Cmp) -> Cmp:
  match a b:
    case SNil{} SNil{}:
      c
    case SNil{} SCon{y, u}:
      cmp.end(c, LT{})
    case SCon{x, t} SNil{}:
      cmp.end(c, GT{})
    case SCon{x, t} SCon{y, u}:
      match c:
        case LT{}:
          LT{}
        case EQ{}:
          cmp.go(t, u, Nat.cmp(code(x), code(y)))
        case GT{}:
          GT{}

type Rel is Data:
  Ahead{}
  Twin{}
  Behind{}

def rel.path(c: Cmp) -> Rel:
  match c:
    case LT{}:
      Ahead{}
    case EQ{}:
      Twin{}
    case GT{}:
      Behind{}

def rel.same(c: Cmp) -> Rel:
  match c:
    case LT{}:
      Behind{}
    case EQ{}:
      Twin{}
    case GT{}:
      Behind{}

def rel.older(e: Bool, +xp: String, +yp: String) -> Rel:
  match e:
    case True{}:
      rel.same(cmp.go(xp, yp, EQ{}))
    case False{}:
      Behind{}

def rel.time(c: Cmp, +xp: String, +xh: Nat, +yp: String, +yh: Nat) -> Rel:
  match c:
    case LT{}:
      rel.older(Nat.is_eq(xh, yh), xp, yp)
    case EQ{}:
      rel.path(cmp.go(xp, yp, EQ{}))
    case GT{}:
      Ahead{}

def rel(+x: It, +y: It) -> Rel:
  match x y:
    case It{+xm, +xp, +xh} It{+ym, +yp, +yh}:
      rel.time(Nat.cmp(xm, ym), xp, xh, yp, yh)

def named.h(e: Bool, +xp: String, +yp: String) -> Bool:
  match e:
    case True{}:
      Cmp.is_eq(cmp.go(xp, yp, EQ{}))
    case False{}:
      False{}

def named(+x: It, +y: It) -> Bool:
  match x y:
    case It{xm, +xp, +xh} It{ym, +yp, +yh}:
      named.h(Nat.is_eq(xh, yh), xp, yp)

def rm.go(t: List<&2, It>, +x: It, y: It, b: Bool) -> List<&2, It>:
  match t:
    case Nil{}:
      match b:
        case True{}:
          Nil{}
        case False{}:
          [y]
    case +z <> u:
      match b:
        case True{}:
          z <> u
        case False{}:
          y <> rm.go(u, x, z, named(x, z))

def ins.go(t: List<&2, It>, +x: It, +y: It, r: Rel) -> List<&2, It>:
  match t:
    case Nil{}:
      match r:
        case Ahead{}:
          x <> rm.go(Nil{}, x, y, named(x, y))
        case Twin{}:
          [y]
        case Behind{}:
          [y, x]
    case +z <> u:
      match r:
        case Ahead{}:
          x <> rm.go(z <> u, x, y, named(x, y))
        case Twin{}:
          y <> z <> u
        case Behind{}:
          y <> ins.go(u, x, z, rel(x, z))

def ins(+x: It, xs: List<&2, It>) -> List<&2, It>:
  match xs:
    case Nil{}:
      [x]
    case +y <> t:
      ins.go(t, x, y, rel(x, y))

type Fin is Data:
  Fin{kept: List<&2, It>, len: Nat, low: Nat}

def low(+m: Nat, n: Nat, +lo: Nat) -> Nat:
  match n:
    case 0n:
      m
    case 1n+j:
      Nat.min(m, lo)

def fin.cons(y: It, f: Fin) -> Fin:
  match y f:
    case It{+m, p, h} Fin{k, +n, lo}:
      Fin{It{m, p, h} <> k, 1n+n, low(m, n, lo)}

def fin(xs: List<&2, It>, c: Nat) -> Fin:
  match xs c:
    case Nil{} c:
      Fin{Nil{}, 0n, 0n}
    case y <> t 0n:
      Fin{Nil{}, 0n, 0n}
    case y <> t 1n+d:
      fin.cons(y, fin(t, d))

def first(xs: List<&2, It>, k: Nat) -> List<&2, It>:
  match xs k:
    case Nil{} k:
      Nil{}
    case y <> t 0n:
      Nil{}
    case y <> t 1n+j:
      y <> first(t, j)

def after(xs: List<&2, It>, s: Nat) -> List<&2, It>:
  match xs s:
    case Nil{} s:
      Nil{}
    case y <> t 0n:
      y <> t
    case y <> t 1n+j:
      after(t, j)

def page(xs: List<&2, It>, +s: Nat, k: Nat) -> List<&2, It>:
  first(after(xs, s), k)

def when(b: Bool, +v: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      None{}

def next(+s: Nat, k: Nat, +len: Nat) -> Maybe<&2, Nat>:
  match k:
    case 0n:
      None{}
    case 1n+j:
      +c = Nat.add(s, 1n+j)
      when(Nat.is_lt(c, len), c)

def past(+s: Nat, +len: Nat) -> Maybe<&2, Nat>:
  when(Bool.and(Nat.is_le(len, s), Nat.is_lt(0n, len)), len)
