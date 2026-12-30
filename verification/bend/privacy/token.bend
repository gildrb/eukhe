import Base

type Class is Data:
  Person{}
  Email{}
  Phone{}
  Ip{}
  Id{}
  ApiKey{}
  Card{}
  Iban{}

def Class.tag(c: Class) -> Nat:
  match c:
    case Person{}:
      0n
    case Email{}:
      1n
    case Phone{}:
      2n
    case Ip{}:
      3n
    case Id{}:
      4n
    case ApiKey{}:
      5n
    case Card{}:
      6n
    case Iban{}:
      7n

def Class.of(n: Nat) -> Maybe<&2, Class>:
  match n:
    case 0n:
      Some{Person{}}
    case 1n:
      Some{Email{}}
    case 2n:
      Some{Phone{}}
    case 3n:
      Some{Ip{}}
    case 4n:
      Some{Id{}}
    case 5n:
      Some{ApiKey{}}
    case 6n:
      Some{Card{}}
    case 7n:
      Some{Iban{}}
    case 8n+p:
      None{}

def Class.eq(a: Class, b: Class) -> Bool:
  Nat.is_eq(Class.tag(a), Class.tag(b))

def reversible(c: Class) -> Bool:
  match c:
    case Person{}:
      True{}
    case Email{}:
      True{}
    case Phone{}:
      True{}
    case Ip{}:
      True{}
    case Id{}:
      True{}
    case ApiKey{}:
      False{}
    case Card{}:
      False{}
    case Iban{}:
      False{}

def mapped.keep(b: Bool, +c: Class, rest: List<&2, Class>) -> List<&2, Class>:
  match b:
    case True{}:
      c <> rest
    case False{}:
      rest

def mapped.go(cs: List<&2, Class>) -> List<&2, Class>:
  match cs:
    case Nil{}:
      Nil{}
    case +c <> rest:
      mapped.keep(reversible(c), c, mapped.go(rest))

def mapped_classes() -> List<&2, Class>:
  mapped.go([Person{}, Email{}, Phone{}, Ip{}, Id{}, ApiKey{}, Card{}, Iban{}])

type Ent is Data:
  Ent{c: Class, v: String}

type Book is Data:
  Book{es: List<&2, Ent>}

def Book.empty() -> Book:
  Book{Nil{}}

def bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def count(es: List<&2, Ent>, +c: Class) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Ent{d, w}:
          Nat.add(bit(Class.eq(c, d)), count(rest, c))

def same(a: String, b: String) -> Bool:
  match a:
    case SNil{}:
      match b:
        case SNil{}:
          True{}
        case SCon{y, bt}:
          False{}
    case SCon{x, at}:
      match b:
        case SNil{}:
          False{}
        case SCon{y, bt}:
          Bool.and(Char.is_eq(x, y), same(at, bt))

def find.at(hit: Bool, +es: List<&2, Ent>, +c: Class, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{1n+count(es, c)}
    case False{}:
      m

def find(es: List<&2, Ent>, +c: Class, +v: String) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      None{}
    case e <> +rest:
      match e:
        case Ent{d, w}:
          find.at(Bool.and(Class.eq(c, d), same(v, w)), rest, c, find(rest, c, v))

def value.at(hit: Bool, +w: String, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match hit:
    case True{}:
      Some{w}
    case False{}:
      m

def value(es: List<&2, Ent>, +c: Class, +i: Nat) -> Maybe<&2, String>:
  match es:
    case Nil{}:
      None{}
    case e <> +rest:
      match e:
        case Ent{d, +w}:
          value.at(Bool.and(Class.eq(c, d), Nat.is_eq(i, 1n+count(rest, c))), w, value(rest, c, i))

type Tok is Data:
  Mapped{i: Nat}
  OneWay{}

type Step is Data:
  Step{m: Book, t: Tok}

def Step.m(r: Step) -> Book:
  match r:
    case Step{m, t}:
      m

def Step.t(r: Step) -> Tok:
  match r:
    case Step{m, t}:
      t

def Book.es(m: Book) -> List<&2, Ent>:
  match m:
    case Book{es}:
      es

def scrub_val.new(+es: List<&2, Ent>, +c: Class, +v: String, f: Maybe<&2, Nat>) -> Step:
  match f:
    case Some{i}:
      Step{Book{es}, Mapped{i}}
    case None{}:
      Step{Book{Ent{c, v} <> es}, Mapped{1n+count(es, c)}}

def scrub_val.of(r: Bool, +m: Book, +c: Class, +v: String) -> Step:
  match r:
    case True{}:
      scrub_val.new(Book.es(m), c, v, find(Book.es(m), c, v))
    case False{}:
      Step{m, OneWay{}}

def scrub_val(+m: Book, +c: Class, +v: String) -> Step:
  scrub_val.of(reversible(c), m, c, v)

type Val is Data:
  Val{c: Class, v: String}

type Toks is Data:
  Toks{m: Book, ts: List<&2, Tok>}

def Toks.m(r: Toks) -> Book:
  match r:
    case Toks{m, ts}:
      m

def Toks.ts(r: Toks) -> List<&2, Tok>:
  match r:
    case Toks{m, ts}:
      ts

def scrub_vals.cons(t: Tok, r: Toks) -> Toks:
  match r:
    case Toks{m, ts}:
      Toks{m, t <> ts}

def scrub_vals(vs: List<&2, Val>, m: Book) -> Toks:
  match vs:
    case Nil{}:
      Toks{m, Nil{}}
    case x <> rest:
      match x:
        case Val{c, v}:
          +r = scrub_val(m, c, v)
          scrub_vals.cons(Step.t(r), scrub_vals(rest, Step.m(r)))

def restore_tok.of(r: Bool, +m: Book, +c: Class, +i: Nat) -> Maybe<&2, String>:
  match r:
    case True{}:
      value(Book.es(m), c, i)
    case False{}:
      None{}

def restore_tok(+m: Book, +c: Class, +i: Nat) -> Maybe<&2, String>:
  restore_tok.of(reversible(c), m, c, i)

type Ref is Data:
  Ref{c: Class, i: Nat}

def restore_toks(rs: List<&2, Ref>, +m: Book) -> List<&2, Maybe<&2, String>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Ref{c, i}:
          restore_tok(m, c, i) <> restore_toks(rest, m)

type Piece is Data:
  Plain{s: String}
  Value{c: Class, v: String}

type Seg is Data:
  Txt{s: String}
  Clear{c: Class, v: String}
  Tok{c: Class, i: Nat}
  Hash{c: Class, v: String}

def vals(xs: List<&2, Piece>) -> List<&2, Val>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Plain{s}:
          vals(rest)
        case Value{c, v}:
          Val{c, v} <> vals(rest)

def fill(xs: List<&2, Piece>, ts: List<&2, Tok>) -> List<&2, Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Plain{s}:
          Txt{s} <> fill(rest, ts)
        case Value{c, v}:
          match ts:
            case Nil{}:
              Clear{c, v} <> fill(rest, Nil{})
            case t <> more:
              match t:
                case Mapped{i}:
                  Tok{c, i} <> fill(rest, more)
                case OneWay{}:
                  Hash{c, v} <> fill(rest, more)

type Out is Data:
  Out{m: Book, ys: List<&2, Seg>}

def Out.m(r: Out) -> Book:
  match r:
    case Out{m, ys}:
      m

def Out.ys(r: Out) -> List<&2, Seg>:
  match r:
    case Out{m, ys}:
      ys

def scrub.fill(+xs: List<&2, Piece>, r: Toks) -> Out:
  match r:
    case Toks{m, ts}:
      Out{m, fill(xs, ts)}

def scrub(m: Book, +xs: List<&2, Piece>) -> Out:
  scrub.fill(xs, scrub_vals(vals(xs), m))

def refs(ys: List<&2, Seg>) -> List<&2, Ref>:
  match ys:
    case Nil{}:
      Nil{}
    case y <> rest:
      match y:
        case Txt{s}:
          refs(rest)
        case Clear{c, v}:
          refs(rest)
        case Tok{c, i}:
          Ref{c, i} <> refs(rest)
        case Hash{c, v}:
          refs(rest)

def back(ys: List<&2, Seg>, fs: List<&2, Maybe<&2, String>>) -> List<&2, Seg>:
  match ys:
    case Nil{}:
      Nil{}
    case y <> rest:
      match y:
        case Txt{s}:
          Txt{s} <> back(rest, fs)
        case Clear{c, v}:
          Clear{c, v} <> back(rest, fs)
        case Hash{c, v}:
          Hash{c, v} <> back(rest, fs)
        case Tok{c, i}:
          match fs:
            case Nil{}:
              Tok{c, i} <> back(rest, Nil{})
            case f <> more:
              match f:
                case None{}:
                  Tok{c, i} <> back(rest, more)
                case Some{v}:
                  Clear{c, v} <> back(rest, more)

def restore(+m: Book, +ys: List<&2, Seg>) -> List<&2, Seg>:
  back(ys, restore_toks(refs(ys), m))

def raw(xs: List<&2, Piece>) -> List<&2, Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Plain{s}:
          Txt{s} <> raw(rest)
        case Value{c, v}:
          Clear{c, v} <> raw(rest)

type Sent is Data:
  Sent{m: Book, yss: List<&2, List<&2, Seg>>}

def Sent.yss(r: Sent) -> List<&2, List<&2, Seg>>:
  match r:
    case Sent{m, yss}:
      yss

def send.cons(y: List<&2, Seg>, r: Sent) -> Sent:
  match r:
    case Sent{m, ys}:
      Sent{m, y <> ys}

def send(ts: List<&2, Bool>, m: Book, +xs: List<&2, Piece>) -> Sent:
  match ts:
    case Nil{}:
      Sent{m, Nil{}}
    case t <> rest:
      match t:
        case True{}:
          +r = scrub(m, xs)
          send.cons(Out.ys(r), send(rest, Out.m(r), xs))
        case False{}:
          send.cons(raw(xs), send(rest, m, xs))
