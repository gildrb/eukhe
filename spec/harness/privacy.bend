import Base
import ../../bend/privacy/ip.bend as Ip
import ../../bend/privacy/token.bend as Tk

type CKind is Data:
  KDec{}
  KHex{}
  KCol{}
  KDot{}
  KLet{}
  KUnd{}
  KDash{}
  KOth{}

def when(hit: Bool, y: CKind, miss: CKind) -> CKind:
  match hit:
    case True{}:
      y
    case False{}:
      miss

def code(c: Char) -> U32:
  match c:
    case Chr{x}:
      x

def in(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_ge(x, lo), U32.is_le(x, hi))

def kind(c: Char) -> CKind:
  match c:
    case Chr{+x}:
      when(in(x, 48, 57), KDec{}, when(in(x, 97, 102), KHex{}, when(in(x, 65, 70), KHex{}, when(U32.is_eq(x, 58), KCol{}, when(U32.is_eq(x, 46), KDot{}, when(in(x, 103, 122), KLet{}, when(in(x, 71, 90), KLet{}, when(U32.is_eq(x, 95), KUnd{}, when(U32.is_eq(x, 170), KUnd{}, when(U32.is_eq(x, 45), KDash{}, KOth{}))))))))))

def dec(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      in(x, 48, 57)

def hex(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(in(x, 48, 57), Bool.or(in(x, 97, 102), in(x, 65, 70)))

def k_alnum(k: CKind) -> Bool:
  match k:
    case KDec{}:
      True{}
    case KHex{}:
      True{}
    case KLet{}:
      True{}
    case KCol{}:
      False{}
    case KDot{}:
      False{}
    case KUnd{}:
      False{}
    case KDash{}:
      False{}
    case KOth{}:
      False{}

def k_word(k: CKind) -> Bool:
  match k:
    case KDec{}:
      True{}
    case KHex{}:
      True{}
    case KLet{}:
      True{}
    case KUnd{}:
      True{}
    case KCol{}:
      False{}
    case KDot{}:
      False{}
    case KDash{}:
      False{}
    case KOth{}:
      False{}

def k_free(k: CKind) -> Bool:
  match k:
    case KDash{}:
      True{}
    case KOth{}:
      True{}
    case KDec{}:
      False{}
    case KHex{}:
      False{}
    case KLet{}:
      False{}
    case KUnd{}:
      False{}
    case KCol{}:
      False{}
    case KDot{}:
      False{}

def k_edge4(k: CKind) -> Bool:
  match k:
    case KCol{}:
      True{}
    case KDash{}:
      True{}
    case KOth{}:
      True{}
    case KDec{}:
      False{}
    case KHex{}:
      False{}
    case KLet{}:
      False{}
    case KUnd{}:
      False{}
    case KDot{}:
      False{}

def k_stop6(k: CKind) -> Bool:
  match k:
    case KLet{}:
      True{}
    case KUnd{}:
      True{}
    case KDash{}:
      True{}
    case KOth{}:
      True{}
    case KDec{}:
      False{}
    case KHex{}:
      False{}
    case KCol{}:
      False{}
    case KDot{}:
      False{}

def k_sep(k: CKind) -> Bool:
  match k:
    case KDot{}:
      True{}
    case KDash{}:
      True{}
    case KDec{}:
      False{}
    case KHex{}:
      False{}
    case KCol{}:
      False{}
    case KLet{}:
      False{}
    case KUnd{}:
      False{}
    case KOth{}:
      False{}

def all_hex(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(hex(c), all_hex(t))

def all_dec(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(dec(c), all_dec(t))

def has_dec(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(dec(c), has_dec(t))

def last(s: String) -> Maybe<&2, Char>:
  match s:
    case SNil{}:
      None{}
    case SCon{c, t}:
      match t:
        case SNil{}:
          Some{c}
        case SCon{d, u}:
          last(SCon{d, u})

def before_last(s: String) -> Maybe<&2, Char>:
  match s:
    case SNil{}:
      None{}
    case SCon{c, t}:
      match t:
        case SNil{}:
          None{}
        case SCon{d, u}:
          match u:
            case SNil{}:
              Some{c}
            case SCon{e, v}:
              before_last(SCon{d, SCon{e, v}})

def octet(+o: String) -> Bool:
  match o:
    case SNil{}:
      False{}
    case SCon{+a, t1}:
      match t1:
        case SNil{}:
          dec(a)
        case SCon{+b, t2}:
          match t2:
            case SNil{}:
              Bool.and(Bool.and(dec(a), dec(b)), Bool.not(Char.is_eq(a, '0')))
            case SCon{+c, t3}:
              match t3:
                case SNil{}:
                  +x = code(a)
                  +y = code(b)
                  Bool.and(Bool.and(Bool.and(dec(a), dec(b)), Bool.and(dec(c), Bool.not(Char.is_eq(a, '0')))), Bool.or(U32.is_lt(x, 50), Bool.and(U32.is_eq(x, 50), Bool.or(U32.is_lt(y, 53), Bool.and(U32.is_eq(y, 53), U32.is_le(code(c), 53))))))
                case SCon{d, t4}:
                  False{}

def quad_ok(q: Ip.Quad) -> Bool:
  match q:
    case Ip.Quad{a, b, c, d}:
      Bool.and(Bool.and(octet(a), octet(b)), Bool.and(octet(c), octet(d)))

def quad_text(q: Ip.Quad, rest: String) -> String:
  match q:
    case Ip.Quad{a, b, c, d}:
      String.append(a, SCon{'.', String.append(b, SCon{'.', String.append(c, SCon{'.', String.append(d, rest)})})})

def group(+g: String) -> Bool:
  Bool.and(all_hex(g), Bool.and(Nat.is_le(1n, String.length(g)), Nat.is_le(String.length(g), 4n)))

def groups(gs: List<&2, String>) -> Bool:
  match gs:
    case Nil{}:
      True{}
    case g <> rest:
      Bool.and(group(g), groups(rest))

def mquad_ok(q: Maybe<&2, Ip.Quad>) -> Bool:
  match q:
    case None{}:
      True{}
    case Some{x}:
      quad_ok(x)

def shaped(a: Ip.Addr) -> Bool:
  match a:
    case Ip.Full{gs, q}:
      Bool.and(groups(gs), mquad_ok(q))
    case Ip.Gap{l, r, q}:
      Bool.and(Bool.and(groups(l), groups(r)), mquad_ok(q))

def join(xs: List<&2, String>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> more:
      match more:
        case Nil{}:
          String.append(x, rest)
        case y <> ys:
          String.append(x, SCon{':', join(y <> ys, rest)})

def quad_items(q: Maybe<&2, Ip.Quad>) -> List<&2, String>:
  match q:
    case None{}:
      Nil{}
    case Some{x}:
      [quad_text(x, "")]

def text6(a: Ip.Addr, rest: String) -> String:
  match a:
    case Ip.Full{gs, q}:
      join(List.append(&2, String, gs, quad_items(q)), rest)
    case Ip.Gap{l, r, q}:
      join(l, SCon{':', SCon{':', join(List.append(&2, String, r, quad_items(q)), rest)}})

def counted(a: Ip.Addr) -> Bool:
  match a:
    case Ip.Full{gs, +q}:
      Nat.is_eq(Nat.add(List.length(&2, String, gs), List.length(&2, String, List.append(&2, String, quad_items(q), quad_items(q)))), 8n)
    case Ip.Gap{l, r, +q}:
      +n = Nat.add(Nat.add(List.length(&2, String, l), List.length(&2, String, r)), List.length(&2, String, List.append(&2, String, quad_items(q), quad_items(q))))
      Bool.and(Nat.is_le(3n, n), Nat.is_le(n, 7n))

def groups_dec(gs: List<&2, String>) -> Bool:
  match gs:
    case Nil{}:
      False{}
    case g <> rest:
      Bool.or(has_dec(g), groups_dec(rest))

def digit(a: Ip.Addr) -> Bool:
  match a:
    case Ip.Full{gs, q}:
      Bool.or(groups_dec(gs), Maybe.is_some(&2, Ip.Quad, q))
    case Ip.Gap{l, r, q}:
      Bool.or(Bool.or(groups_dec(l), groups_dec(r)), Maybe.is_some(&2, Ip.Quad, q))

def ans(ok: Bool, n: Nat) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{n}
    case False{}:
      None{}

def stops6(t: String) -> Bool:
  match t:
    case SNil{}:
      True{}
    case SCon{c, u}:
      k_stop6(kind(c))

def free(m: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{c}:
      k_free(kind(c))

def first(t: String) -> Maybe<&2, Char>:
  match t:
    case SNil{}:
      None{}
    case SCon{c, u}:
      Some{c}

def pad(+g: String) -> String:
  String.append(String.repeat("0", Nat.sub(4n, String.length(g))), String.to_lower(g))

def hexs(gs: List<&2, String>) -> String:
  match gs:
    case Nil{}:
      SNil{}
    case g <> rest:
      String.append(pad(g), hexs(rest))

def dval(s: String, acc: U32) -> U32:
  match s:
    case SNil{}:
      acc
    case SCon{Chr{x}, t}:
      dval(t, U32.add(U32.mul(acc, 10), U32.sub(x, 48)))

def nib(+v: U32) -> Char:
  Chr{U32.add(v, U32.add(48, U32.mul(Bool.to_u32(U32.is_ge(v, 10)), 39)))}

def byte(+v: U32, rest: String) -> String:
  SCon{nib(U32.shrn(v, 4n)), SCon{nib(U32.and(v, 15)), rest}}

def hexq(q: Ip.Quad) -> String:
  match q:
    case Ip.Quad{a, b, c, d}:
      byte(dval(a, 0), byte(dval(b, 0), byte(dval(c, 0), byte(dval(d, 0), SNil{}))))

def mhexq(q: Maybe<&2, Ip.Quad>) -> String:
  match q:
    case None{}:
      SNil{}
    case Some{x}:
      hexq(x)

def value6(a: Ip.Addr) -> String:
  match a:
    case Ip.Full{gs, q}:
      String.append(hexs(gs), mhexq(q))
    case Ip.Gap{+l, +r, +q}:
      +n = Nat.add(Nat.add(List.length(&2, String, l), List.length(&2, String, r)), List.length(&2, String, List.append(&2, String, quad_items(q), quad_items(q))))
      String.append(hexs(List.append(&2, String, l, List.append(&2, String, List.replicate(String, Nat.sub(8n, n), "0"), r))), mhexq(q))

def prefix96(mapped: Bool) -> String:
  match mapped:
    case True{}:
      "00000000000000000000ffff"
    case False{}:
      "000000000000000000000000"

def special6(+v: String) -> Bool:
  +o = String.drop(v, 24n)
  Bool.and(Bool.or(String.starts_with(v, prefix96(False{})), String.starts_with(v, prefix96(True{}))), Bool.or(String.starts_with(o, "00"), Bool.or(String.starts_with(o, "7f"), String.starts_with(o, "ff"))))

def take6(+a: Ip.Addr, +before: String, +t: String) -> Maybe<&2, Nat>:
  ans(Bool.and(Bool.and(Bool.and(Bool.and(counted(a), digit(a)), Bool.not(special6(value6(a)))), free(last(before))), free(first(t))), String.length(text6(a, "")))

def k_dec(k: CKind) -> Bool:
  match k:
    case KDec{}:
      True{}
    case KHex{}:
      False{}
    case KCol{}:
      False{}
    case KDot{}:
      False{}
    case KLet{}:
      False{}
    case KUnd{}:
      False{}
    case KDash{}:
      False{}
    case KOth{}:
      False{}

def stops4(t: String) -> Bool:
  match t:
    case SNil{}:
      True{}
    case SCon{c, u}:
      Bool.not(k_dec(kind(c)))

def first_ok(q: Ip.Quad) -> Bool:
  match q:
    case Ip.Quad{+a, b, c, d}:
      Bool.not(Bool.or(String.eq(a, "0"), Bool.or(String.eq(a, "127"), String.eq(a, "255"))))

def after4.sep(t: String) -> Bool:
  match t:
    case SNil{}:
      True{}
    case SCon{c, u}:
      Bool.not(k_alnum(kind(c)))

def after4(t: String) -> Bool:
  match t:
    case SNil{}:
      True{}
    case SCon{+c, u}:
      Bool.and(Bool.not(k_word(kind(c))), Bool.or(Bool.not(k_sep(kind(c))), after4.sep(u)))

def mletter(m: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{c}:
      match c:
        case Chr{+x}:
          Bool.or(in(x, 65, 90), in(x, 97, 122))

def before4.of(m: Maybe<&2, Char>, p: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{+c}:
      Bool.and(k_edge4(kind(c)), Bool.not(Bool.and(Char.is_eq(c, '/'), mletter(p))))

def before4(+b: String) -> Bool:
  before4.of(last(b), before_last(b))

def take4(+q: Ip.Quad, +before: String, +t: String, ctx: Bool) -> Maybe<&2, Nat>:
  ans(Bool.and(Bool.and(Bool.and(first_ok(q), after4(t)), before4(before)), Bool.not(ctx)), String.length(quad_text(q, "")))

def reversible(c: Tk.Class) -> Bool:
  match c:
    case Tk.Person{}:
      True{}
    case Tk.Email{}:
      True{}
    case Tk.Phone{}:
      True{}
    case Tk.Ip{}:
      True{}
    case Tk.Id{}:
      True{}
    case Tk.ApiKey{}:
      False{}
    case Tk.Card{}:
      False{}
    case Tk.Iban{}:
      False{}

def raw(xs: List<&2, Tk.Piece>) -> List<&2, Tk.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Txt{s} <> raw(rest)
        case Tk.Value{c, v}:
          Tk.Clear{c, v} <> raw(rest)

def mask.of(r: Bool, +c: Tk.Class, +v: String) -> Tk.Seg:
  match r:
    case True{}:
      Tk.Clear{c, v}
    case False{}:
      Tk.Hash{c, v}

def mask(xs: List<&2, Tk.Piece>) -> List<&2, Tk.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Txt{s} <> mask(rest)
        case Tk.Value{+c, v}:
          mask.of(reversible(c), c, v) <> mask(rest)

def no_secret(xs: List<&2, Tk.Piece>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          no_secret(rest)
        case Tk.Value{c, v}:
          Bool.and(reversible(c), no_secret(rest))

def shape.of(r: Bool, +c: Tk.Class, +v: String) -> Tk.Seg:
  match r:
    case True{}:
      Tk.Tok{c, 0n}
    case False{}:
      Tk.Hash{c, v}

def shape(xs: List<&2, Tk.Piece>) -> List<&2, Tk.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Tk.Plain{s}:
          Tk.Txt{s} <> shape(rest)
        case Tk.Value{+c, v}:
          shape.of(reversible(c), c, v) <> shape(rest)

def erase(ys: List<&2, Tk.Seg>) -> List<&2, Tk.Seg>:
  match ys:
    case Nil{}:
      Nil{}
    case y <> rest:
      match y:
        case Tk.Txt{s}:
          Tk.Txt{s} <> erase(rest)
        case Tk.Clear{c, v}:
          Tk.Clear{c, v} <> erase(rest)
        case Tk.Tok{c, i}:
          Tk.Tok{c, 0n} <> erase(rest)
        case Tk.Hash{c, v}:
          Tk.Hash{c, v} <> erase(rest)

def class_of(y: Tk.Seg) -> Maybe<&2, Tk.Class>:
  match y:
    case Tk.Txt{s}:
      None{}
    case Tk.Clear{c, v}:
      Some{c}
    case Tk.Tok{c, i}:
      Some{c}
    case Tk.Hash{c, v}:
      Some{c}

def secret_of(m: Maybe<&2, Tk.Class>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{c}:
      Bool.not(reversible(c))

def secret_seg(y: Tk.Seg) -> Bool:
  secret_of(class_of(y))

def creds.keep(b: Bool, +y: Tk.Seg, rest: List<&2, Tk.Seg>) -> List<&2, Tk.Seg>:
  match b:
    case True{}:
      y <> rest
    case False{}:
      rest

def creds(ys: List<&2, Tk.Seg>) -> List<&2, Tk.Seg>:
  match ys:
    case Nil{}:
      Nil{}
    case +y <> rest:
      creds.keep(secret_seg(y), y, creds(rest))

def sends(ts: List<&2, Bool>, +y: List<&2, Tk.Seg>, +r: List<&2, Tk.Seg>) -> List<&2, List<&2, Tk.Seg>>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      match t:
        case True{}:
          y <> sends(rest, y, r)
        case False{}:
          r <> sends(rest, y, r)
