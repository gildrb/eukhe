import Base

type Z is Data:
  Up{n: Nat}
  Down{n: Nat}

type Over is Data:
  Under{}
  Early{}
  Blocks{}

def limit_at(w: Nat, r: Z) -> Nat:
  match r:
    case Up{a}:
      Nat.sub(1n+w, a)
    case Down{a}:
      Nat.add(2n+a, w)

def over.early(early: Bool) -> Over:
  match early:
    case True{}:
      Early{}
    case False{}:
      Under{}

def over.margin(+lim: Nat, t: Nat, m: Z) -> Over:
  match m:
    case Up{c}:
      match c:
        case 0n:
          Under{}
        case 1n+b:
          over.early(Nat.is_le(Nat.sub(lim, 1n+b), t))
    case Down{c}:
      Under{}

def over.at(blocks: Bool, +lim: Nat, t: Nat, m: Z) -> Over:
  match blocks:
    case True{}:
      Blocks{}
    case False{}:
      over.margin(lim, t, m)

def over(on: Bool, +t: Nat, w: Nat, r: Z, m: Z) -> Over:
  match on:
    case False{}:
      Under{}
    case True{}:
      match w:
        case 0n:
          Under{}
        case 1n+v:
          +lim = limit_at(1n+v, r)
          over.at(Nat.is_le(lim, t), lim, t, m)

def hard_at(w: Nat, r: Z) -> Nat:
  match r:
    case Up{a}:
      1n+w
    case Down{a}:
      Nat.add(2n+a, w)

def due.at(past: Bool, +last: Nat, +w: Nat, r: Z, m: Z) -> Over:
  match past:
    case True{}:
      Blocks{}
    case False{}:
      over(True{}, last, w, r, m)

def due(on: Bool, +t: Nat, +last: Nat, w: Nat, +r: Z, m: Z) -> Over:
  match on:
    case False{}:
      Under{}
    case True{}:
      match w:
        case 0n:
          Under{}
        case 1n++v:
          due.at(Nat.is_le(hard_at(1n+v, r), t), last, 1n+v, r, m)

def start(w: Nat, r: Z, m: Z) -> Nat:
  match m:
    case Up{c}:
      Nat.sub(limit_at(w, r), c)
    case Down{c}:
      limit_at(w, r)

def target(w: Nat, r: Z, m: Z) -> Nat:
  Nat.div(start(w, r, m), 2n)

def least(a: Nat, b: Nat, le: Bool) -> Nat:
  match le:
    case True{}:
      a
    case False{}:
      b

def budget(w: Nat, r: Z, m: Z, +keep: Nat, base: Nat) -> Nat:
  match w:
    case 0n:
      keep
    case 1n+v:
      +room = Nat.sub(target(1n+v, r, m), base)
      least(keep, room, Nat.is_le(keep, room))

def has(cuts: List<&2, Nat>, +k: Nat) -> Bool:
  match cuts:
    case Nil{}:
      False{}
    case c <> rest:
      Bool.or(Nat.is_eq(c, k), has(rest, k))

def less(xs: List<&2, Nat>, t: Nat) -> Nat:
  match xs:
    case Nil{}:
      t
    case x <> rest:
      less(rest, Nat.sub(t, x))

def kept_within(xs: List<&2, Nat>, k: Nat, +room: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      match k:
        case 0n:
          True{}
        case 1n+j:
          Bool.and(Nat.is_le(x, room), kept_within(rest, j, Nat.sub(room, x)))

def newest.end(hit: Bool, k: Nat) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{k}
    case False{}:
      None{}

def newest(xs: List<&2, Nat>, +cuts: List<&2, Nat>, +k: Nat, hit: Bool) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      newest.end(hit, k)
    case x <> rest:
      match hit:
        case True{}:
          Some{k}
        case False{}:
          newest(rest, cuts, 1n+k, has(cuts, 1n+k))

def walk.cut(c: Bool, +k: Nat, best: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match c:
    case True{}:
      Some{k}
    case False{}:
      best

def walk.over(best: Maybe<&2, Nat>, xs: List<&2, Nat>, +cuts: List<&2, Nat>, +k: Nat) -> Maybe<&2, Nat>:
  match best:
    case None{}:
      newest(xs, cuts, k, has(cuts, k))
    case Some{j}:
      Some{j}

def walk.fits(xs: List<&2, Nat>, +b: Nat, acc: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Nat.is_le(Nat.add(acc, x), b)

def walk(xs: List<&2, Nat>, +cuts: List<&2, Nat>, +b: Nat, acc: Nat, +k: Nat, best: Maybe<&2, Nat>, fits: Bool) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      best
    case x <> +rest:
      match fits:
        case True{}:
          +a = Nat.add(acc, x)
          walk(rest, cuts, b, a, 1n+k, walk.cut(has(cuts, 1n+k), 1n+k, best), walk.fits(rest, b, a))
        case False{}:
          walk.over(best, rest, cuts, 1n+k)

def cut.left.at(lt: Bool, k: Nat) -> Maybe<&2, Nat>:
  match lt:
    case True{}:
      Some{k}
    case False{}:
      None{}

def cut.left(c: Maybe<&2, Nat>, full: Nat) -> Maybe<&2, Nat>:
  match c:
    case None{}:
      None{}
    case Some{+k}:
      cut.left.at(Nat.is_lt(k, full), k)

def cut(+xs: List<&2, Nat>, +cuts: List<&2, Nat>, +b: Nat, full: Nat) -> Maybe<&2, Nat>:
  cut.left(walk(xs, cuts, b, 0n, 0n, None{}, walk.fits(xs, b, 0n)), full)

type Plan is Data:
  Plan{over: Over, cut: Maybe<&2, Nat>}

def Plan.over(p: Plan) -> Over:
  match p:
    case Plan{o, c}:
      o

def Plan.cut(p: Plan) -> Maybe<&2, Nat>:
  match p:
    case Plan{o, c}:
      c

def early.reach(c: Maybe<&2, Nat>, xs: List<&2, Nat>, +base: Nat, +tgt: Nat) -> Over:
  match c:
    case None{}:
      Under{}
    case Some{k}:
      over.early(Bool.and(Nat.is_le(base, tgt), kept_within(xs, k, Nat.sub(tgt, base))))

def gate(o: Over, c: Maybe<&2, Nat>, xs: List<&2, Nat>, base: Nat, tgt: Nat) -> Over:
  match o:
    case Under{}:
      Under{}
    case Early{}:
      early.reach(c, xs, base, tgt)
    case Blocks{}:
      match c:
        case None{}:
          Under{}
        case Some{k}:
          Blocks{}

def plan(on: Bool, +t: Nat, +last: Nat, +w: Nat, +r: Z, +m: Z, +keep: Nat, full: Nat, +xs: List<&2, Nat>, +cuts: List<&2, Nat>) -> Plan:
  +base = less(xs, t)
  +c = cut(xs, cuts, budget(w, r, m, keep, base), full)
  Plan{gate(due(on, t, last, w, r, m), c, xs, base, target(w, r, m)), c}
