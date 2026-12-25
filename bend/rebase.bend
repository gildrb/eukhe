import Base

type Edit is Data:
  Edit{start: Nat, end: Nat, lines: List<&2, Nat>}

type Why is Data:
  Invalid{at: Nat}
  Moved{at: Nat}
  Ambiguous{at: Nat}
  Crossed{at: Nat}
  TooLarge{}

type Outcome is Data:
  Rebased{edits: List<&2, Edit>}
  Conflict{why: Why}

type Land is Data:
  Lands{edit: Edit}
  Fails{why: Why}

type Hits is Data:
  HNone{}
  HOne{at: Nat}
  HMany{}

type Win is Data:
  Win{la: Bool, lines: List<&2, Nat>, ha: Bool, off: Nat, len: Nat}

def ctx() -> Nat:
  8n

def when(-R: Type, c: Bool, yes: Unit -> R, no: Unit -> R) -> R:
  match c:
    case True{}:
      yes(Unit{})
    case False{}:
      no(Unit{})

def floor.of(ins: Bool, +t: Nat) -> Nat:
  match ins:
    case True{}:
      1n+t
    case False{}:
      t

def floor(+s: Nat, +t: Nat) -> Nat:
  floor.of(Nat.is_eq(s, t), t)

def check.at(ok: Bool, +i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      rest
    case False{}:
      Some{i}

def check.go(es: List<&2, Edit>, +n: Nat, +f: Nat, +i: Nat) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      None{}
    case Con{e, rest}:
      match e:
        case Edit{+s, +t, ls}:
          check.at(Bool.and(Nat.is_le(f, s), Bool.and(Nat.is_le(s, t), Nat.is_le(t, n))), i, check.go(rest, n, floor(s, t), 1n+i))

def check(es: List<&2, Edit>, +n: Nat) -> Maybe<&2, Nat>:
  check.go(es, n, 0n, 0n)

def same(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, ys}:
      False{}
    case Con{x, xs} Nil{}:
      False{}
    case Con{x, xs} Con{y, ys}:
      Bool.and(Nat.is_eq(x, y), same(xs, ys))

def fits(w: List<&2, Nat>, y: List<&2, Nat>) -> Bool:
  match w y:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{c, ct}:
      True{}
    case Con{a, wt} Nil{}:
      False{}
    case Con{a, wt} Con{c, yt}:
      when(Bool, Nat.is_eq(a, c), u => fits(wt, yt), u => False{})

def seen(acc: Maybe<&2, Nat>, go: Unit -> Hits) -> Hits:
  match acc:
    case None{}:
      go(Unit{})
    case Some{a}:
      HMany{}

def found(acc: Maybe<&2, Nat>) -> Hits:
  match acc:
    case None{}:
      HNone{}
    case Some{a}:
      HOne{a}

def scan(x: List<&2, Nat>, +w: List<&2, Nat>, +j: Nat, +acc: Maybe<&2, Nat>) -> Hits:
  match x:
    case Nil{}:
      when(Hits, fits(w, Nil{}), u => seen(acc, v => HOne{j}), u => found(acc))
    case Con{+c, +t}:
      when(Hits, fits(w, Con{c, t}), u => seen(acc, v => scan(t, w, 1n+j, Some{j})), u => scan(t, w, 1n+j, acc))

def placed(la: Bool, ha: Bool, +j: Nat, +wl: Nat, +xl: Nat) -> Bool:
  Bool.and(Bool.or(Bool.not(la), Nat.is_eq(j, 0n)), Bool.or(Bool.not(ha), Nat.is_eq(Nat.add(j, wl), xl)))

def keep(ok: Bool, +j: Nat) -> Hits:
  match ok:
    case True{}:
      HOne{j}
    case False{}:
      HNone{}

def anchor(r: Hits, la: Bool, ha: Bool, +wl: Nat, +xl: Nat) -> Hits:
  match r:
    case HNone{}:
      HNone{}
    case HOne{+j}:
      keep(placed(la, ha, j, wl, xl), j)
    case HMany{}:
      HMany{}

def hits(+x: List<&2, Nat>, la: Bool, +w: List<&2, Nat>, ha: Bool) -> Hits:
  anchor(scan(x, w, 0n, None{}), la, ha, List.length(&2, Nat, w), List.length(&2, Nat, x))

def window(+b: List<&2, Nat>, +s: Nat, +t: Nat, +k: Nat) -> Win:
  +lo = Nat.sub(s, k)
  +lc = List.take(&2, Nat, List.drop(&2, Nat, b, lo), Nat.sub(s, lo))
  +rg = List.take(&2, Nat, List.drop(&2, Nat, b, s), Nat.sub(t, s))
  +rc = List.take(&2, Nat, List.drop(&2, Nat, b, t), k)
  Win{Nat.is_lt(s, k), List.append(&2, Nat, lc, List.append(&2, Nat, rg, rc)), Nat.is_lt(List.length(&2, Nat, b), Nat.add(t, k)), List.length(&2, Nat, lc), List.length(&2, Nat, rg)}

def land.at(ch: Hits, cb: Hits, +off: Nat, +len: Nat, ls: List<&2, Nat>, +i: Nat, next: Unit -> Land) -> Land:
  match ch:
    case HNone{}:
      Fails{Moved{i}}
    case HOne{+j}:
      match cb:
        case HOne{x}:
          Lands{Edit{Nat.add(j, off), Nat.add(Nat.add(j, off), len), ls}}
        case HNone{}:
          next(Unit{})
        case HMany{}:
          next(Unit{})
    case HMany{}:
      next(Unit{})

def land.win(w: Win, +b: List<&2, Nat>, +h: List<&2, Nat>, ls: List<&2, Nat>, +i: Nat, next: Unit -> Land) -> Land:
  match w:
    case Win{+la, +lw, +ha, off, len}:
      land.at(hits(h, la, lw, ha), hits(b, la, lw, ha), off, len, ls, i, next)

def land.go(fuel: Nat, +b: List<&2, Nat>, +h: List<&2, Nat>, +s: Nat, +t: Nat, +ls: List<&2, Nat>, +k: Nat, +i: Nat) -> Land:
  match fuel:
    case 0n:
      Fails{Ambiguous{i}}
    case 1n+p:
      land.win(window(b, s, t, k), b, h, ls, i, u => land.go(p, b, h, s, t, ls, 1n+k, i))

def first.of(ins: Bool) -> Nat:
  match ins:
    case True{}:
      1n
    case False{}:
      0n

def first(+s: Nat, +t: Nat) -> Nat:
  first.of(Nat.is_eq(s, t))

def land(+b: List<&2, Nat>, +h: List<&2, Nat>, e: Edit, +i: Nat) -> Land:
  match e:
    case Edit{+s, +t, ls}:
      land.go(Nat.sub(1n+ctx(), first(s, t)), b, h, s, t, ls, first(s, t), i)

def land_all.at(l: Land, r: Outcome) -> Outcome:
  match l:
    case Lands{f}:
      match r:
        case Rebased{fs}:
          Rebased{f <> fs}
        case Conflict{w}:
          Conflict{w}
    case Fails{w}:
      Conflict{w}

def land_all(es: List<&2, Edit>, +b: List<&2, Nat>, +h: List<&2, Nat>, +i: Nat) -> Outcome:
  match es:
    case Nil{}:
      Rebased{Nil{}}
    case Con{e, rest}:
      land_all.at(land(b, h, e, i), land_all(rest, b, h, 1n+i))

def crossed.at(c: Maybe<&2, Nat>, fs: List<&2, Edit>) -> Outcome:
  match c:
    case None{}:
      Rebased{fs}
    case Some{i}:
      Conflict{Crossed{i}}

def crossed(o: Outcome, +m: Nat) -> Outcome:
  match o:
    case Rebased{+fs}:
      crossed.at(check(fs, m), fs)
    case Conflict{w}:
      Conflict{w}

def rebase.at(c: Maybe<&2, Nat>, eq: Bool, +b: List<&2, Nat>, +h: List<&2, Nat>, +es: List<&2, Edit>) -> Outcome:
  match c:
    case Some{i}:
      Conflict{Invalid{i}}
    case None{}:
      match eq:
        case True{}:
          Rebased{es}
        case False{}:
          crossed(land_all(es, b, h, 0n), List.length(&2, Nat, h))

def rebase(+b: List<&2, Nat>, +h: List<&2, Nat>, +es: List<&2, Edit>) -> Outcome:
  rebase.at(check(es, List.length(&2, Nat, b)), same(b, h), b, h, es)
