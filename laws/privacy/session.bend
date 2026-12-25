import Base
import ../../bend/privacy/token.bend as Tk
import ../../spec/harness/privacy.bend as S
import ../../spec/harness/privacy_map.bend as Sm

def session.go(xss: List<&2, List<&2, Tk.Piece>>, m: Tk.Book) -> Tk.Book:
  match xss:
    case Nil{}:
      m
    case xs <> rest:
      session.go(rest, Tk.Out.m(Tk.scrub(m, xs)))

def session(xss: List<&2, List<&2, Tk.Piece>>) -> Tk.Book:
  session.go(xss, Tk.Book.empty())

def history(xss: List<&2, List<&2, Tk.Piece>>) -> List<&2, Tk.Piece>:
  List.concat(&2, Tk.Piece, xss)

def has(xs: List<&2, Tk.Piece>, +c: Tk.Class, +v: String) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          has(rest, c, v)
        case Tk.Value{d, w}:
          Bool.or(Bool.and(Sm.same_class(c, d), String.eq(v, w)), has(rest, c, v))

def same_seg(y: Tk.Seg, z: Tk.Seg) -> Bool:
  match y:
    case Tk.Txt{s}:
      match z:
        case Tk.Txt{t}:
          String.eq(s, t)
        case Tk.Clear{d, w}:
          False{}
        case Tk.Tok{d, j}:
          False{}
        case Tk.Hash{d, w}:
          False{}
    case Tk.Clear{c, v}:
      match z:
        case Tk.Txt{t}:
          False{}
        case Tk.Clear{d, w}:
          Bool.and(Sm.same_class(c, d), String.eq(v, w))
        case Tk.Tok{d, j}:
          False{}
        case Tk.Hash{d, w}:
          False{}
    case Tk.Tok{c, i}:
      match z:
        case Tk.Txt{t}:
          False{}
        case Tk.Clear{d, w}:
          False{}
        case Tk.Tok{d, j}:
          Bool.and(Sm.same_class(c, d), Nat.is_eq(i, j))
        case Tk.Hash{d, w}:
          False{}
    case Tk.Hash{c, v}:
      match z:
        case Tk.Txt{t}:
          False{}
        case Tk.Clear{d, w}:
          False{}
        case Tk.Tok{d, j}:
          False{}
        case Tk.Hash{d, w}:
          Bool.and(Sm.same_class(c, d), String.eq(v, w))

def brought(h: List<&2, Tk.Piece>, y: Tk.Seg, z: Tk.Seg) -> Bool:
  match y:
    case Tk.Txt{s}:
      False{}
    case Tk.Clear{c, v}:
      False{}
    case Tk.Tok{c, i}:
      match z:
        case Tk.Txt{t}:
          False{}
        case Tk.Clear{+d, w}:
          Bool.and(Bool.and(Sm.same_class(c, d), S.reversible(d)), has(h, d, w))
        case Tk.Tok{d, j}:
          False{}
        case Tk.Hash{d, w}:
          False{}
    case Tk.Hash{c, v}:
      False{}

def all_came(+h: List<&2, Tk.Piece>, ys: List<&2, Tk.Seg>, zs: List<&2, Tk.Seg>) -> Bool:
  match ys:
    case Nil{}:
      match zs:
        case Nil{}:
          True{}
        case z <> zr:
          False{}
    case +y <> yr:
      match zs:
        case Nil{}:
          False{}
        case +z <> zr:
          Bool.and(Bool.or(same_seg(y, z), brought(h, y, z)), all_came(h, yr, zr))

def before.at(hit: Bool, +d: Tk.Class, +w: String, rest: List<&2, Tk.Piece>) -> List<&2, Tk.Piece>:
  match hit:
    case True{}:
      Nil{}
    case False{}:
      Tk.Value{d, w} <> rest

def before(xs: List<&2, Tk.Piece>, +c: Tk.Class, +v: String) -> List<&2, Tk.Piece>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Plain{s} <> before(rest, c, v)
        case Tk.Value{+d, +w}:
          before.at(Bool.and(Sm.same_class(c, d), String.eq(v, w)), d, w, before(rest, c, v))

def kinds.at(last: Bool, n: Nat) -> Nat:
  match last:
    case True{}:
      1n+n
    case False{}:
      n

def kinds(xs: List<&2, Tk.Piece>, +c: Tk.Class) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> +rest:
      match x:
        case Tk.Plain{s}:
          kinds(rest, c)
        case Tk.Value{d, +w}:
          kinds.at(Bool.and(Sm.same_class(c, d), Bool.not(has(rest, c, w))), kinds(rest, c))

def number(+xs: List<&2, Tk.Piece>, +c: Tk.Class, +v: String) -> Nat:
  1n+kinds(before(xs, c, v), c)

def numbered.of(r: Bool, +all: List<&2, Tk.Piece>, +c: Tk.Class, +v: String) -> Tk.Seg:
  match r:
    case True{}:
      Tk.Tok{c, number(all, c, v)}
    case False{}:
      Tk.Hash{c, v}

def numbered(+all: List<&2, Tk.Piece>, xs: List<&2, Tk.Piece>) -> List<&2, Tk.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Txt{s} <> numbered(all, rest)
        case Tk.Value{+c, +v}:
          numbered.of(S.reversible(c), all, c, v) <> numbered(all, rest)

law privacy_session_restores_own:
  for +xss: List<&2, List<&2, Tk.Piece>>
  for +ys: List<&2, Tk.Seg>
  {all_came(history(xss), ys, Tk.restore(session(xss), ys)) == True{} : Bool}

law privacy_session_numbers_from_one:
  for +xss: List<&2, List<&2, Tk.Piece>>
  for +xs: List<&2, Tk.Piece>
  {Tk.Out.ys(Tk.scrub(session(xss), xs)) == numbered(List.append(&2, Tk.Piece, history(xss), xs), xs) : List<&2, Tk.Seg>}

def b_text() -> List<&2, Tk.Piece>:
  [Tk.Plain{"ping "}, Tk.Value{Tk.Ip{}, "10.0.0.2"}]

law privacy_session_example:
  {Tk.Out.ys(Tk.scrub(session([[Tk.Value{Tk.Ip{}, "10.0.0.1"}]]), b_text())) == [Tk.Txt{"ping "}, Tk.Tok{Tk.Ip{}, 2n}] : List<&2, Tk.Seg>} & {Tk.Out.ys(Tk.scrub(session([]), b_text())) == [Tk.Txt{"ping "}, Tk.Tok{Tk.Ip{}, 1n}] : List<&2, Tk.Seg>} & {Tk.restore(session([b_text()]), [Tk.Tok{Tk.Ip{}, 1n}]) == [Tk.Clear{Tk.Ip{}, "10.0.0.2"}] : List<&2, Tk.Seg>} & {Tk.restore(session([]), [Tk.Tok{Tk.Ip{}, 1n}]) == [Tk.Tok{Tk.Ip{}, 1n}] : List<&2, Tk.Seg>}
