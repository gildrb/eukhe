import Base
import ../../bend/privacy/token.bend as Tk
import ./privacy.bend as S

def ord(c: Tk.Class) -> Nat:
  match c:
    case Tk.Person{}:
      0n
    case Tk.Email{}:
      1n
    case Tk.Phone{}:
      2n
    case Tk.Ip{}:
      3n
    case Tk.Id{}:
      4n
    case Tk.ApiKey{}:
      5n
    case Tk.Card{}:
      6n
    case Tk.Iban{}:
      7n

def same_class(a: Tk.Class, b: Tk.Class) -> Bool:
  Nat.is_eq(ord(a), ord(b))

def held.add(hit: Bool, xs: List<&2, String>, +w: String) -> List<&2, String>:
  match hit:
    case True{}:
      List.append(&2, String, xs, [w])
    case False{}:
      xs

def held(es: List<&2, Tk.Ent>, +c: Tk.Class) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Tk.Ent{d, w}:
          held.add(same_class(c, d), held(rest, c), w)

def place.later(m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      None{}
    case Some{i}:
      Some{1n+i}

def place.at(hit: Bool, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{1n}
    case False{}:
      place.later(m)

def place(xs: List<&2, String>, +v: String) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case x <> rest:
      place.at(String.eq(v, x), place(rest, v))

def at(xs: List<&2, String>, i: Nat) -> Maybe<&2, String>:
  match xs:
    case Nil{}:
      None{}
    case x <> rest:
      match i:
        case 0n:
          None{}
        case 1n+j:
          match j:
            case 0n:
              Some{x}
            case 1n+k:
              at(rest, j)

def fresh(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{i}:
      False{}

def distinct(es: List<&2, Tk.Ent>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> +rest:
      match e:
        case Tk.Ent{+d, +w}:
          Bool.and(fresh(place(held(rest, d), w)), distinct(rest))

def book_distinct(b: Tk.Book) -> Bool:
  match b:
    case Tk.Book{es}:
      distinct(es)

def scrub1.place(m: Maybe<&2, Nat>, +es: List<&2, Tk.Ent>, +c: Tk.Class, +v: String) -> Tk.Step:
  match m:
    case Some{i}:
      Tk.Step{Tk.Book{es}, Tk.Mapped{i}}
    case None{}:
      Tk.Step{Tk.Book{Tk.Ent{c, v} <> es}, Tk.Mapped{1n+List.length(&2, String, held(es, c))}}

def scrub1.of(back: Bool, b: Tk.Book, +c: Tk.Class, +v: String) -> Tk.Step:
  match back:
    case True{}:
      match b:
        case Tk.Book{+es}:
          scrub1.place(place(held(es, c), v), es, c, v)
    case False{}:
      Tk.Step{b, Tk.OneWay{}}

def scrub1(b: Tk.Book, +c: Tk.Class, +v: String) -> Tk.Step:
  scrub1.of(S.reversible(c), b, c, v)

def step_book(r: Tk.Step) -> Tk.Book:
  match r:
    case Tk.Step{m, t}:
      m

def step_tok(r: Tk.Step) -> Tk.Tok:
  match r:
    case Tk.Step{m, t}:
      t

def push(t: Tk.Tok, r: Tk.Toks) -> Tk.Toks:
  match r:
    case Tk.Toks{m, ts}:
      Tk.Toks{m, t <> ts}

def scrub_vals(vs: List<&2, Tk.Val>, b: Tk.Book) -> Tk.Toks:
  match vs:
    case Nil{}:
      Tk.Toks{b, Nil{}}
    case x <> rest:
      match x:
        case Tk.Val{c, v}:
          +r = scrub1(b, c, v)
          push(step_tok(r), scrub_vals(rest, step_book(r)))

def toks_book(r: Tk.Toks) -> Tk.Book:
  match r:
    case Tk.Toks{m, ts}:
      m

def restore1.of(back: Bool, b: Tk.Book, +c: Tk.Class, +i: Nat) -> Maybe<&2, String>:
  match back:
    case True{}:
      match b:
        case Tk.Book{es}:
          at(held(es, c), i)
    case False{}:
      None{}

def restore1(b: Tk.Book, +c: Tk.Class, +i: Nat) -> Maybe<&2, String>:
  restore1.of(S.reversible(c), b, c, i)

def restore_toks(rs: List<&2, Tk.Ref>, +b: Tk.Book) -> List<&2, Maybe<&2, String>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Tk.Ref{c, i}:
          restore1(b, c, i) <> restore_toks(rest, b)

def vals(xs: List<&2, Tk.Piece>) -> List<&2, Tk.Val>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          vals(rest)
        case Tk.Value{c, v}:
          Tk.Val{c, v} <> vals(rest)

def seg(+c: Tk.Class, +v: String, t: Tk.Tok) -> Tk.Seg:
  match t:
    case Tk.Mapped{i}:
      Tk.Tok{c, i}
    case Tk.OneWay{}:
      Tk.Hash{c, v}

def fill(xs: List<&2, Tk.Piece>, ts: List<&2, Tk.Tok>) -> List<&2, Tk.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Txt{s} <> fill(rest, ts)
        case Tk.Value{+c, +v}:
          match ts:
            case Nil{}:
              Tk.Clear{c, v} <> fill(rest, Nil{})
            case t <> more:
              seg(c, v, t) <> fill(rest, more)

def text(+xs: List<&2, Tk.Piece>, r: Tk.Toks) -> Tk.Out:
  match r:
    case Tk.Toks{m, ts}:
      Tk.Out{m, fill(xs, ts)}

def scrub_text(+xs: List<&2, Tk.Piece>, b: Tk.Book) -> Tk.Out:
  text(xs, scrub_vals(vals(xs), b))

def out_book(r: Tk.Out) -> Tk.Book:
  match r:
    case Tk.Out{m, ys}:
      m

def out_ys(r: Tk.Out) -> List<&2, Tk.Seg>:
  match r:
    case Tk.Out{m, ys}:
      ys

def restore_seg.tok(+c: Tk.Class, +i: Nat, f: Maybe<&2, String>) -> Tk.Seg:
  match f:
    case None{}:
      Tk.Tok{c, i}
    case Some{v}:
      Tk.Clear{c, v}

def restore_seg(+b: Tk.Book, y: Tk.Seg) -> Tk.Seg:
  match y:
    case Tk.Txt{s}:
      Tk.Txt{s}
    case Tk.Clear{c, v}:
      Tk.Clear{c, v}
    case Tk.Tok{+c, +i}:
      restore_seg.tok(c, i, restore1(b, c, i))
    case Tk.Hash{c, v}:
      Tk.Hash{c, v}

def restore_text(ys: List<&2, Tk.Seg>, +b: Tk.Book) -> List<&2, Tk.Seg>:
  match ys:
    case Nil{}:
      Nil{}
    case y <> rest:
      restore_seg(b, y) <> restore_text(rest, b)

def send.cons(y: List<&2, Tk.Seg>, r: Tk.Sent) -> Tk.Sent:
  match r:
    case Tk.Sent{m, yss}:
      Tk.Sent{m, y <> yss}

def send(ts: List<&2, Bool>, b: Tk.Book, +xs: List<&2, Tk.Piece>) -> Tk.Sent:
  match ts:
    case Nil{}:
      Tk.Sent{b, Nil{}}
    case t <> rest:
      match t:
        case True{}:
          +r = scrub_text(xs, b)
          send.cons(out_ys(r), send(rest, out_book(r), xs))
        case False{}:
          send.cons(S.raw(xs), send(rest, b, xs))
