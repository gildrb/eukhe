import Base

type Ent is Data:
  Ent{key: Nat, api: Nat, data: Nat, tlm: Maybe<&2, Nat>, compat: Maybe<&2, Nat>, featured: Maybe<&2, Nat>, headers: Maybe<&2, Nat>}

type Fld is Data:
  Tlm{}
  Compat{}
  Featured{}
  Headers{}

type Src is Data:
  Bundled{}
  Compiled{}

type Cat is Data:
  Cat{src: Src, ents: List<&2, Ent>}

def Ent.key(e: Ent) -> Nat:
  match e:
    case Ent{k, a, d, t, c, f, h}:
      k

def Ent.api(e: Ent) -> Nat:
  match e:
    case Ent{k, a, d, t, c, f, h}:
      a

def Ent.data(e: Ent) -> Nat:
  match e:
    case Ent{k, a, d, t, c, f, h}:
      d

def Ent.opt(e: Ent, f: Fld) -> Maybe<&2, Nat>:
  match e:
    case Ent{k, a, d, t, c, ft, h}:
      match f:
        case Tlm{}:
          t
        case Compat{}:
          c
        case Featured{}:
          ft
        case Headers{}:
          h

type Slot is Data:
  Slot{key: Nat, api: Nat, data: Nat, opt: Maybe<&2, Nat>}

def Ent.slot(+e: Ent, f: Fld) -> Slot:
  Slot{Ent.key(e), Ent.api(e), Ent.data(e), Ent.opt(e, f)}

def slot(m: Maybe<&2, Ent>, f: Fld) -> Maybe<&2, Slot>:
  match m:
    case None{}:
      None{}
    case Some{e}:
      Some{Ent.slot(e, f)}

def key.at(+xs: List<&2, Ent>, +k: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case e <> rest:
      Nat.is_eq(Ent.key(e), k)

def find.go(xs: List<&2, Ent>, +k: Nat, hit: Bool) -> Maybe<&2, Ent>:
  match xs:
    case Nil{}:
      None{}
    case e <> +rest:
      match hit:
        case True{}:
          Some{e}
        case False{}:
          find.go(rest, k, key.at(rest, k))

def find(+xs: List<&2, Ent>, +k: Nat) -> Maybe<&2, Ent>:
  find.go(xs, k, key.at(xs, k))

def has(+xs: List<&2, Ent>, +k: Nat) -> Bool:
  Maybe.is_some(&2, Ent, find(xs, k))

def count.go(xs: List<&2, Ent>, +k: Nat, hit: Bool) -> Nat:
  match xs:
    case Nil{}:
      0n
    case e <> +rest:
      match hit:
        case True{}:
          1n+count.go(rest, k, key.at(rest, k))
        case False{}:
          count.go(rest, k, key.at(rest, k))

def count(+xs: List<&2, Ent>, +k: Nat) -> Nat:
  count.go(xs, k, key.at(xs, k))

def fill(o: Maybe<&2, Nat>, c: Maybe<&2, Nat>, same: Bool) -> Maybe<&2, Nat>:
  match o:
    case Some{v}:
      Some{v}
    case None{}:
      match same:
        case True{}:
          c
        case False{}:
          None{}

def merge(b: Ent, c: Ent) -> Ent:
  match b c:
    case Ent{bk, +ba, bd, bt, bc, bf, bh} Ent{ck, +ca, cd, ct, cc, cf, ch}:
      +same = Nat.is_eq(ba, ca)
      Ent{bk, ba, bd, fill(bt, ct, same), fill(bc, cc, same), fill(bf, cf, same), fill(bh, ch, same)}

def with(+b: Ent, m: Maybe<&2, Ent>) -> Ent:
  match m:
    case None{}:
      b
    case Some{c}:
      merge(b, c)

def bundled(bs: List<&2, Ent>, +cs: List<&2, Ent>) -> List<&2, Ent>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> rest:
      with(b, find(cs, Ent.key(b))) <> bundled(rest, cs)

def seen.at(+cs: List<&2, Ent>, +bs: List<&2, Ent>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> rest:
      has(bs, Ent.key(c))

def extra.go(cs: List<&2, Ent>, +bs: List<&2, Ent>, seen: Bool) -> List<&2, Ent>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> +rest:
      match seen:
        case True{}:
          extra.go(rest, bs, seen.at(rest, bs))
        case False{}:
          c <> extra.go(rest, bs, seen.at(rest, bs))

def extra(+cs: List<&2, Ent>, +bs: List<&2, Ent>) -> List<&2, Ent>:
  extra.go(cs, bs, seen.at(cs, bs))

def union(+bs: List<&2, Ent>, +cs: List<&2, Ent>) -> List<&2, Ent>:
  List.append(&2, Ent, bundled(bs, cs), extra(cs, bs))

def Cat.ents(c: Cat) -> List<&2, Ent>:
  match c:
    case Cat{s, xs}:
      xs

def read.go(s: Src, +xs: List<&2, Ent>, +b: Cat) -> List<&2, Ent>:
  match s:
    case Bundled{}:
      union(xs, Cat.ents(b))
    case Compiled{}:
      union(Cat.ents(b), xs)

def read(a: Cat, +b: Cat) -> List<&2, Ent>:
  match a:
    case Cat{s, xs}:
      read.go(s, xs, b)

type Tab is Data:
  TNil{}
  TNode{v: Maybe<&2, Ent>, l: Tab, r: Tab}

def key.z(k: Nat) -> Bool:
  Nat.is_eq(k, 0n)

def key.odd(k: Nat) -> Bool:
  Nat.is_eq(Nat.mod(Nat.sub(k, 1n), 2n), 1n)

def key.half(k: Nat) -> Nat:
  Nat.div(Nat.sub(k, 1n), 2n)

def look(t: Tab, +k: Nat, z: Bool, odd: Bool) -> Maybe<&2, Ent>:
  match t:
    case TNil{}:
      None{}
    case TNode{v, l, r}:
      match z:
        case True{}:
          v
        case False{}:
          match odd:
            case True{}:
              +h = key.half(k)
              look(r, h, key.z(h), key.odd(h))
            case False{}:
              +h = key.half(k)
              look(l, h, key.z(h), key.odd(h))

def find.t(t: Tab, +k: Nat) -> Maybe<&2, Ent>:
  look(t, k, key.z(k), key.odd(k))

def keep(v: Maybe<&2, Ent>, e: Ent) -> Maybe<&2, Ent>:
  match v:
    case None{}:
      Some{e}
    case Some{x}:
      Some{x}

def put(fuel: Nat, t: Tab, +k: Nat, z: Bool, odd: Bool, e: Ent) -> Tab:
  match fuel:
    case 0n:
      t
    case 1n+f:
      match t:
        case TNil{}:
          match z:
            case True{}:
              TNode{Some{e}, TNil{}, TNil{}}
            case False{}:
              match odd:
                case True{}:
                  +h = key.half(k)
                  TNode{None{}, TNil{}, put(f, TNil{}, h, key.z(h), key.odd(h), e)}
                case False{}:
                  +h = key.half(k)
                  TNode{None{}, put(f, TNil{}, h, key.z(h), key.odd(h), e), TNil{}}
        case TNode{v, l, r}:
          match z:
            case True{}:
              TNode{keep(v, e), l, r}
            case False{}:
              match odd:
                case True{}:
                  +h = key.half(k)
                  TNode{v, l, put(f, r, h, key.z(h), key.odd(h), e)}
                case False{}:
                  +h = key.half(k)
                  TNode{v, put(f, l, h, key.z(h), key.odd(h), e), r}

def tab(xs: List<&2, Ent>, t: Tab) -> Tab:
  match xs:
    case Nil{}:
      t
    case +e <> rest:
      +k = Ent.key(e)
      tab(rest, put(1n+k, t, k, key.z(k), key.odd(k), e))

def bundled.t(bs: List<&2, Ent>, +ct: Tab) -> List<&2, Ent>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> rest:
      with(b, find.t(ct, Ent.key(b))) <> bundled.t(rest, ct)

def seen.t(+cs: List<&2, Ent>, +bt: Tab) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> rest:
      Maybe.is_some(&2, Ent, find.t(bt, Ent.key(c)))

def extra.t(cs: List<&2, Ent>, +bt: Tab, seen: Bool) -> List<&2, Ent>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> +rest:
      match seen:
        case True{}:
          extra.t(rest, bt, seen.t(rest, bt))
        case False{}:
          c <> extra.t(rest, bt, seen.t(rest, bt))

def fast(+bs: List<&2, Ent>, +cs: List<&2, Ent>) -> List<&2, Ent>:
  +bt = tab(bs, TNil{})
  List.append(&2, Ent, bundled.t(bs, tab(cs, TNil{})), extra.t(cs, bt, seen.t(cs, bt)))
