import Base

type Ty is Data:
  TNat{}
  TBool{}

type Val is Data:
  VNat{n: Nat}
  VBool{b: Bool}

def Val.ty(v: Val) -> Ty:
  match v:
    case VNat{n}:
      TNat{}
    case VBool{b}:
      TBool{}

def Ty.eq(a: Ty, b: Ty) -> Bool:
  match a b:
    case TNat{} TNat{}:
      True{}
    case TNat{} TBool{}:
      False{}
    case TBool{} TNat{}:
      False{}
    case TBool{} TBool{}:
      True{}

type Scope is Data:
  Global{}
  Local{}

type Decl is Data:
  Decl{id: Nat, ty: Ty, scope: Scope, persist: Bool, replicate: Bool, init: Val}

def Decl.id(d: Decl) -> Nat:
  match d:
    case Decl{i, t, s, p, r, v}:
      i

def Decl.ty(d: Decl) -> Ty:
  match d:
    case Decl{i, t, s, p, r, v}:
      t

def Decl.local(d: Decl) -> Bool:
  match d:
    case Decl{i, t, s, p, r, v}:
      match s:
        case Global{}:
          False{}
        case Local{}:
          True{}

def Decl.persist(d: Decl) -> Bool:
  match d:
    case Decl{i, t, s, p, r, v}:
      p

def Decl.replicate(d: Decl) -> Bool:
  match d:
    case Decl{i, t, s, p, r, v}:
      r

def Decl.init(d: Decl) -> Val:
  match d:
    case Decl{i, t, s, p, r, v}:
      v

def Decl.typed(d: Decl) -> Bool:
  match d:
    case Decl{i, t, s, p, r, v}:
      Ty.eq(Val.ty(v), t)

def id.at(+ds: List<&2, Decl>, +x: Nat) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> rest:
      Nat.is_eq(Decl.id(d), x)

def find.go(ds: List<&2, Decl>, +x: Nat, hit: Bool) -> Maybe<&2, Decl>:
  match ds:
    case Nil{}:
      None{}
    case d <> +rest:
      match hit:
        case True{}:
          Some{d}
        case False{}:
          find.go(rest, x, id.at(rest, x))

def find(+ds: List<&2, Decl>, +x: Nat) -> Maybe<&2, Decl>:
  find.go(ds, x, id.at(ds, x))

def declare.at(taken: Bool, good: Bool, +ds: List<&2, Decl>, +d: Decl) -> List<&2, Decl>:
  match taken:
    case True{}:
      ds
    case False{}:
      match good:
        case True{}:
          List.append(&2, Decl, ds, [d])
        case False{}:
          ds

def declare(+ds: List<&2, Decl>, +d: Decl) -> List<&2, Decl>:
  declare.at(Maybe.is_some(&2, Decl, find(ds, Decl.id(d))), Decl.typed(d), ds, d)

def registry.go(xs: List<&2, Decl>, +ds: List<&2, Decl>) -> List<&2, Decl>:
  match xs:
    case Nil{}:
      ds
    case d <> rest:
      registry.go(rest, declare(ds, d))

def registry(xs: List<&2, Decl>) -> List<&2, Decl>:
  registry.go(xs, Nil{})

def unique(ds: List<&2, Decl>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case +d <> +rest:
      Bool.and(Bool.not(Maybe.is_some(&2, Decl, find(rest, Decl.id(d)))), unique(rest))

def all_typed(ds: List<&2, Decl>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case +d <> rest:
      Bool.and(Decl.typed(d), all_typed(rest))

type Bind is Data:
  Bind{id: Nat, val: Val}

def Bind.id(s: Bind) -> Nat:
  match s:
    case Bind{i, v}:
      i

def Bind.val(s: Bind) -> Val:
  match s:
    case Bind{i, v}:
      v

type Layer is Data:
  Config{}
  Agent{}

def valid.at(m: Maybe<&2, Decl>, l: Layer, +s: Bind) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+d}:
      match l:
        case Config{}:
          Ty.eq(Val.ty(Bind.val(s)), Decl.ty(d))
        case Agent{}:
          Bool.and(Decl.local(d), Ty.eq(Val.ty(Bind.val(s)), Decl.ty(d)))

def valid(+ds: List<&2, Decl>, l: Layer, +s: Bind) -> Bool:
  valid.at(find(ds, Bind.id(s)), l, s)

def hit.when(eq: Bool, +ds: List<&2, Decl>, +l: Layer, +s: Bind) -> Bool:
  match eq:
    case True{}:
      valid(ds, l, s)
    case False{}:
      False{}

def hit.at(+ss: List<&2, Bind>, +ds: List<&2, Decl>, +l: Layer, +x: Nat) -> Bool:
  match ss:
    case Nil{}:
      False{}
    case +s <> rest:
      hit.when(Nat.is_eq(Bind.id(s), x), ds, l, s)

def layer.go(ss: List<&2, Bind>, +ds: List<&2, Decl>, +l: Layer, +x: Nat, cur: Maybe<&2, Val>, hit: Bool) -> Maybe<&2, Val>:
  match ss:
    case Nil{}:
      cur
    case s <> +rest:
      match hit:
        case True{}:
          layer.go(rest, ds, l, x, Some{Bind.val(s)}, hit.at(rest, ds, l, x))
        case False{}:
          layer.go(rest, ds, l, x, cur, hit.at(rest, ds, l, x))

def layer(+ss: List<&2, Bind>, +ds: List<&2, Decl>, +l: Layer, +x: Nat, cur: Maybe<&2, Val>) -> Maybe<&2, Val>:
  layer.go(ss, ds, l, x, cur, hit.at(ss, ds, l, x))

type Ag is Data:
  Ag{profile: List<&2, Bind>, sets: List<&2, Bind>}

def Ag.profile(a: Ag) -> List<&2, Bind>:
  match a:
    case Ag{p, s}:
      p

def Ag.sets(a: Ag) -> List<&2, Bind>:
  match a:
    case Ag{p, s}:
      s

def over(+ds: List<&2, Decl>, +a: Ag, +x: Nat, base: Val) -> Val:
  Maybe.default(&2, Val, layer(Ag.sets(a), ds, Agent{}, x, layer(Ag.profile(a), ds, Agent{}, x, None{})), base)

def root.val(+ds: List<&2, Decl>, +cfg: List<&2, Bind>, +x: Nat, d: Decl) -> Val:
  Maybe.default(&2, Val, layer(cfg, ds, Config{}, x, None{}), Decl.init(d))

def chain(fam: List<&2, Ag>, +ds: List<&2, Decl>, +x: Nat, base: Val) -> Val:
  match fam:
    case Nil{}:
      base
    case a <> rest:
      chain(rest, ds, x, over(ds, a, x, base))

def value.at(m: Maybe<&2, Decl>, +ds: List<&2, Decl>, +cfg: List<&2, Bind>, fam: List<&2, Ag>, +x: Nat) -> Maybe<&2, Val>:
  match m:
    case None{}:
      None{}
    case Some{d}:
      Some{chain(fam, ds, x, root.val(ds, cfg, x, d))}

def value(+ds: List<&2, Decl>, +cfg: List<&2, Bind>, +fam: List<&2, Ag>, +x: Nat) -> Maybe<&2, Val>:
  value.at(find(ds, x), ds, cfg, fam, x)

def typed.at(m: Maybe<&2, Decl>, v: Maybe<&2, Val>) -> Bool:
  match m:
    case None{}:
      match v:
        case None{}:
          True{}
        case Some{y}:
          False{}
    case Some{d}:
      match v:
        case None{}:
          False{}
        case Some{y}:
          Ty.eq(Val.ty(y), Decl.ty(d))

type Flag is Data:
  Persist{}
  Replicate{}

def flag.at(m: Maybe<&2, Decl>, f: Flag) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{d}:
      match f:
        case Persist{}:
          Decl.persist(d)
        case Replicate{}:
          Decl.replicate(d)

def out.at(+ss: List<&2, Bind>, +ds: List<&2, Decl>, +f: Flag) -> Bool:
  match ss:
    case Nil{}:
      False{}
    case +s <> rest:
      Bool.and(flag.at(find(ds, Bind.id(s)), f), valid(ds, Agent{}, s))

def written.go(ss: List<&2, Bind>, +ds: List<&2, Decl>, +f: Flag, hit: Bool) -> List<&2, Bind>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> +rest:
      match hit:
        case True{}:
          s <> written.go(rest, ds, f, out.at(rest, ds, f))
        case False{}:
          written.go(rest, ds, f, out.at(rest, ds, f))

def written(+ss: List<&2, Bind>, +ds: List<&2, Decl>, +f: Flag) -> List<&2, Bind>:
  written.go(ss, ds, f, out.at(ss, ds, f))

def all_flag(ss: List<&2, Bind>, +ds: List<&2, Decl>, +f: Flag) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case +s <> rest:
      Bool.and(flag.at(find(ds, Bind.id(s)), f), all_flag(rest, ds, f))

def flip(+x: Nat, v: Maybe<&2, Val>) -> Maybe<&2, Bind>:
  match v:
    case None{}:
      None{}
    case Some{y}:
      match y:
        case VNat{n}:
          None{}
        case VBool{b}:
          Some{Bind{x, VBool{Bool.not(b)}}}

def add(a: Ag, s: Maybe<&2, Bind>) -> Ag:
  match a:
    case Ag{p, ss}:
      match s:
        case None{}:
          Ag{p, ss}
        case Some{t}:
          Ag{p, List.append(&2, Bind, ss, [t])}

def toggle(+ds: List<&2, Decl>, +cfg: List<&2, Bind>, +fam: List<&2, Ag>, +a: Ag, +x: Nat) -> Ag:
  add(a, flip(x, value(ds, cfg, List.append(&2, Ag, fam, [a]), x)))

type Cmd is Data:
  CSet{id: Nat, val: Val}
  CToggle{id: Nat}
  CRun{name: Nat}
  CGone{name: Nat}

type Alias is Data:
  Alias{name: Nat, body: List<&2, Cmd>}

def name.at(+as: List<&2, Alias>, +n: Nat) -> Bool:
  match as:
    case Nil{}:
      False{}
    case a <> rest:
      match a:
        case Alias{m, b}:
          Nat.is_eq(m, n)

def body.go(as: List<&2, Alias>, +n: Nat, hit: Bool) -> List<&2, Cmd>:
  match as:
    case Nil{}:
      [CGone{n}]
    case Alias{m, b} <> +rest:
      match hit:
        case True{}:
          b
        case False{}:
          body.go(rest, n, name.at(rest, n))

def body(+as: List<&2, Alias>, +n: Nat) -> List<&2, Cmd>:
  body.go(as, n, name.at(as, n))

type Exp is Data:
  Flat{cmds: List<&2, Cmd>}
  Cycle{name: Nat}
  Unknown{name: Nat}

def rev(xs: List<&2, Cmd>, acc: List<&2, Cmd>) -> List<&2, Cmd>:
  match xs:
    case Nil{}:
      acc
    case x <> rest:
      rev(rest, x <> acc)

def expand.go(d: Nat, cs: List<&2, Cmd>, +as: List<&2, Alias>, acc: Exp) -> Exp:
  match d:
    case 0n:
      match cs:
        case Nil{}:
          acc
        case c <> rest:
          match c:
            case CSet{i, v}:
              match acc:
                case Flat{out}:
                  expand.go(0n, rest, as, Flat{CSet{i, v} <> out})
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CToggle{i}:
              match acc:
                case Flat{out}:
                  expand.go(0n, rest, as, Flat{CToggle{i} <> out})
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CRun{n}:
              match acc:
                case Flat{out}:
                  Cycle{n}
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CGone{n}:
              match acc:
                case Flat{out}:
                  Unknown{n}
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
    case 1n+(+e):
      match cs:
        case Nil{}:
          acc
        case c <> rest:
          match c:
            case CSet{i, v}:
              match acc:
                case Flat{out}:
                  expand.go(1n+e, rest, as, Flat{CSet{i, v} <> out})
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CToggle{i}:
              match acc:
                case Flat{out}:
                  expand.go(1n+e, rest, as, Flat{CToggle{i} <> out})
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CRun{n}:
              match acc:
                case Flat{out}:
                  expand.go(1n+e, rest, as, expand.go(e, body(as, n), as, Flat{out}))
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}
            case CGone{n}:
              match acc:
                case Flat{out}:
                  Unknown{n}
                case Cycle{m}:
                  Cycle{m}
                case Unknown{m}:
                  Unknown{m}

def fin(e: Exp) -> Exp:
  match e:
    case Flat{out}:
      Flat{rev(out, Nil{})}
    case Cycle{n}:
      Cycle{n}
    case Unknown{n}:
      Unknown{n}

def expand(cs: List<&2, Cmd>, +as: List<&2, Alias>) -> Exp:
  fin(expand.go(1n+List.length(&2, Alias, as), cs, as, Flat{Nil{}}))

def plain(cs: List<&2, Cmd>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> rest:
      match c:
        case CSet{i, v}:
          plain(rest)
        case CToggle{i}:
          plain(rest)
        case CRun{n}:
          False{}
        case CGone{n}:
          False{}

def Exp.plain(e: Exp) -> Bool:
  match e:
    case Flat{cs}:
      plain(cs)
    case Cycle{n}:
      True{}
    case Unknown{n}:
      True{}

type KeyBind is Data:
  KeyBind{key: Nat, cmds: List<&2, Cmd>}

def key.at(+bs: List<&2, KeyBind>, +k: Nat) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case b <> rest:
      match b:
        case KeyBind{j, c}:
          Nat.is_eq(j, k)

def bound.go(bs: List<&2, KeyBind>, +k: Nat, hit: Bool) -> List<&2, Cmd>:
  match bs:
    case Nil{}:
      Nil{}
    case KeyBind{j, c} <> +rest:
      match hit:
        case True{}:
          c
        case False{}:
          bound.go(rest, k, key.at(rest, k))

def bound(+bs: List<&2, KeyBind>, +k: Nat) -> List<&2, Cmd>:
  bound.go(bs, k, key.at(bs, k))

def press(+bs: List<&2, KeyBind>, +k: Nat, +as: List<&2, Alias>) -> Exp:
  expand(bound(bs, k), as)

def chainm(fam: List<&2, Ag>, +ds: List<&2, Decl>, +x: Nat, cur: Maybe<&2, Val>) -> Maybe<&2, Val>:
  match fam:
    case Nil{}:
      cur
    case Ag{p, s} <> rest:
      chainm(rest, ds, x, layer(s, ds, Agent{}, x, layer(p, ds, Agent{}, x, cur)))

def layered(+ds: List<&2, Decl>, +cfg: List<&2, Bind>, fam: List<&2, Ag>, +x: Nat) -> Maybe<&2, Val>:
  chainm(fam, ds, x, layer(cfg, ds, Config{}, x, None{}))

type Refusal is Data:
  Accept{}
  Twice{id: Nat}
  BadInit{id: Nat}

def taken.at(+xs: List<&2, Decl>, +ds: List<&2, Decl>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case d <> rest:
      Maybe.is_some(&2, Decl, find(ds, Decl.id(d)))

def typed.first(+xs: List<&2, Decl>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case d <> rest:
      Decl.typed(d)

def refusal.go(xs: List<&2, Decl>, +ds: List<&2, Decl>, taken: Bool, good: Bool) -> Refusal:
  match xs:
    case Nil{}:
      Accept{}
    case +d <> +rest:
      match taken:
        case True{}:
          Twice{Decl.id(d)}
        case False{}:
          match good:
            case True{}:
              +kept = List.append(&2, Decl, ds, [d])
              refusal.go(rest, kept, taken.at(rest, kept), typed.first(rest))
            case False{}:
              BadInit{Decl.id(d)}

def refusal(+xs: List<&2, Decl>) -> Refusal:
  refusal.go(xs, Nil{}, taken.at(xs, Nil{}), typed.first(xs))

type Check is Data:
  CkUndeclared{}
  CkGlobal{}
  CkType{}
  CkFine{}

def check.ty(ok: Bool) -> Check:
  match ok:
    case True{}:
      CkFine{}
    case False{}:
      CkType{}

def check.local(local: Bool, ok: Bool) -> Check:
  match local:
    case True{}:
      check.ty(ok)
    case False{}:
      CkGlobal{}

def check.at(m: Maybe<&2, Decl>, l: Layer, +s: Bind) -> Check:
  match m:
    case None{}:
      CkUndeclared{}
    case Some{+d}:
      match l:
        case Config{}:
          check.ty(Ty.eq(Val.ty(Bind.val(s)), Decl.ty(d)))
        case Agent{}:
          check.local(Decl.local(d), Ty.eq(Val.ty(Bind.val(s)), Decl.ty(d)))

def check(+ds: List<&2, Decl>, l: Layer, +s: Bind) -> Check:
  check.at(find(ds, Bind.id(s)), l, s)

type Tog is Data:
  TgUndeclared{}
  TgGlobal{}
  TgNotBool{}
  TgFlip{set: Bind}

def tog.flip(m: Maybe<&2, Bind>) -> Tog:
  match m:
    case None{}:
      TgNotBool{}
    case Some{b}:
      TgFlip{b}

def tog.local(local: Bool, +ds: List<&2, Decl>, +cfg: List<&2, Bind>, +fam: List<&2, Ag>, +x: Nat) -> Tog:
  match local:
    case True{}:
      tog.flip(flip(x, value(ds, cfg, fam, x)))
    case False{}:
      TgGlobal{}

def tog.at(m: Maybe<&2, Decl>, l: Layer, +ds: List<&2, Decl>, +cfg: List<&2, Bind>, +fam: List<&2, Ag>, +x: Nat) -> Tog:
  match m:
    case None{}:
      TgUndeclared{}
    case Some{d}:
      match l:
        case Config{}:
          tog.flip(flip(x, value(ds, cfg, fam, x)))
        case Agent{}:
          tog.local(Decl.local(d), ds, cfg, fam, x)

def tog(+ds: List<&2, Decl>, +cfg: List<&2, Bind>, +fam: List<&2, Ag>, l: Layer, +x: Nat) -> Tog:
  tog.at(find(ds, x), l, ds, cfg, fam, x)

def doc.pick(local: Bool, merged: List<&2, Bind>, global: List<&2, Bind>) -> List<&2, Bind>:
  match local:
    case True{}:
      merged
    case False{}:
      global

def doc.one(x: Nat, m: Maybe<&2, Val>, rest: List<&2, Bind>) -> List<&2, Bind>:
  match m:
    case None{}:
      rest
    case Some{v}:
      Bind{x, v} <> rest

def doc.first(taken: Bool, x: Nat, m: Maybe<&2, Val>, rest: List<&2, Bind>) -> List<&2, Bind>:
  match taken:
    case True{}:
      rest
    case False{}:
      doc.one(x, m, rest)

def document.go(xs: List<&2, Decl>, +ds: List<&2, Decl>, +merged: List<&2, Bind>, +global: List<&2, Bind>, +before: List<&2, Decl>) -> List<&2, Bind>:
  match xs:
    case Nil{}:
      Nil{}
    case +d <> rest:
      +x = Decl.id(d)
      doc.first(Maybe.is_some(&2, Decl, find(before, x)), x, layer(doc.pick(Decl.local(d), merged, global), ds, Config{}, x, None{}), document.go(rest, ds, merged, global, List.append(&2, Decl, before, [d])))

def document(+ds: List<&2, Decl>, +merged: List<&2, Bind>, +global: List<&2, Bind>) -> List<&2, Bind>:
  document.go(ds, ds, merged, global, Nil{})

def drop.at(hit: Bool, s: Bind, rest: List<&2, Bind>) -> List<&2, Bind>:
  match hit:
    case True{}:
      rest
    case False{}:
      s <> rest

def drop(ss: List<&2, Bind>, +x: Nat) -> List<&2, Bind>:
  match ss:
    case Nil{}:
      Nil{}
    case +s <> rest:
      drop.at(Nat.is_eq(Bind.id(s), x), s, drop(rest, x))

def save(g: List<&2, Bind>, +s: Bind) -> List<&2, Bind>:
  List.append(&2, Bind, drop(g, Bind.id(s)), [s])

def stores(doc: List<&2, Bind>, g: List<&2, Bind>, p: List<&2, Bind>) -> List<&2, Bind>:
  List.append(&2, Bind, doc, List.append(&2, Bind, g, p))
