import Base

def page(ps: List<&2, Nat>, s: Nat, k: Nat) -> List<&2, Nat>:
  List.take(&2, Nat, List.drop(&2, Nat, ps, s), k)

def next.put(after: List<&2, Nat>, c: Nat) -> Maybe<&2, Nat>:
  match after:
    case Nil{}:
      None{}
    case h <> t:
      Some{c}

def next(ps: List<&2, Nat>, +s: Nat, k: Nat) -> Maybe<&2, Nat>:
  match k:
    case 0n:
      None{}
    case 1n+j:
      +c = Nat.add(s, 1n+j)
      next.put(List.drop(&2, Nat, ps, c), c)

def upto.go(t: Nat, +i: Nat) -> List<&2, Nat>:
  match t:
    case 0n:
      Nil{}
    case 1n+u:
      i <> upto.go(u, 1n+i)

def upto(t: Nat) -> List<&2, Nat>:
  upto.go(t, 0n)

def past(ps: List<&2, Nat>, s: Nat) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case h <> t:
      List.is_empty(&2, Nat, List.drop(&2, Nat, h <> t, s))

def grep.next(multi: Bool, ps: List<&2, Nat>, +s: Nat, k: Nat) -> Maybe<&2, Nat>:
  match multi:
    case True{}:
      next(ps, s, k)
    case False{}:
      None{}

def grep.past(multi: Bool, ps: List<&2, Nat>, s: Nat) -> Bool:
  match multi:
    case True{}:
      past(ps, s)
    case False{}:
      False{}

def page.n(+t: Nat, +s: Nat, k: Nat) -> List<&2, Nat>:
  upto.go(Nat.min(k, Nat.sub(t, s)), s)

def next.n.put(left: Nat, c: Nat) -> Maybe<&2, Nat>:
  match left:
    case 0n:
      None{}
    case 1n+x:
      Some{c}

def next.n(+t: Nat, +s: Nat, k: Nat) -> Maybe<&2, Nat>:
  match k:
    case 0n:
      None{}
    case 1n+j:
      +c = Nat.add(s, 1n+j)
      next.n.put(Nat.sub(t, c), c)

def past.n(t: Nat, s: Nat) -> Bool:
  match t:
    case 0n:
      False{}
    case 1n+u:
      Nat.is_eq(Nat.sub(1n+u, s), 0n)

def grep.next.n(multi: Bool, +t: Nat, +s: Nat, k: Nat) -> Maybe<&2, Nat>:
  match multi:
    case True{}:
      next.n(t, s, k)
    case False{}:
      None{}

def grep.past.n(multi: Bool, t: Nat, s: Nat) -> Bool:
  match multi:
    case True{}:
      past.n(t, s)
    case False{}:
      False{}

def multi_cap() -> Nat:
  20n

def single_cap() -> Nat:
  200n

def files_page() -> Nat:
  20n

type Scope is Data:
  Scope{multi: Bool, p: Nat, s: Nat, k: Nat}

def scope.of(multi: Bool, skip: Nat, k: Nat) -> Scope:
  match multi:
    case True{}:
      Scope{True{}, multi_cap(), skip, k}
    case False{}:
      Scope{False{}, single_cap(), 0n, k}

def scope.k(lim: Maybe<&2, Nat>) -> Nat:
  match lim:
    case None{}:
      files_page()
    case Some{l}:
      1n+l

def scope(roots: Nat, dirs: Nat, skip: Nat, lim: Maybe<&2, Nat>) -> Scope:
  scope.of(Bool.or(Nat.is_lt(1n, roots), Nat.is_lt(0n, dirs)), skip, scope.k(lim))

type Reason is Data:
  Binary{}
  Unreadable{}
  Excluded{}
  Link{}
  Broken{}

type Form is Data:
  Opened{hits: Nat, big: Bool}
  Skip{why: Reason}

type Ent is Data:
  Ent{id: Nat, form: Form}

type Class is Data:
  NoMatch{}
  Shown{}
  PagedOut{}
  Unsearched{}
  Skipped{why: Reason}

type Out is Data:
  Out{id: Nat, cls: Class, cut: Bool, partial: Bool}

def Reason.opened(r: Reason) -> Bool:
  match r:
    case Binary{}:
      True{}
    case Unreadable{}:
      True{}
    case Excluded{}:
      False{}
    case Link{}:
      False{}
    case Broken{}:
      False{}

def onpage(+n: Nat, +s: Nat, k: Nat) -> Bool:
  Bool.and(Nat.is_le(s, n), Nat.is_lt(n, Nat.add(s, k)))

def page.cls(on: Bool) -> Class:
  match on:
    case True{}:
      Shown{}
    case False{}:
      PagedOut{}

def hit.cls(h: Nat, +s: Nat, +k: Nat, +n: Nat) -> Class:
  match h:
    case 0n:
      NoMatch{}
    case 1n+g:
      page.cls(onpage(n, s, k))

def stop.cls(+why: Reason, opened: Bool) -> Class:
  match opened:
    case True{}:
      Unsearched{}
    case False{}:
      Skipped{why}

def skip.cls(+why: Reason, rem: Nat) -> Class:
  match rem:
    case 0n:
      stop.cls(why, Reason.opened(why))
    case 1n+r:
      Skipped{why}

def out(e: Ent, +p: Nat, +s: Nat, +k: Nat, +rem: Nat, +n: Nat) -> Out:
  match e:
    case Ent{i, f}:
      match f:
        case Opened{+h, big}:
          match rem:
            case 0n:
              Out{i, Unsearched{}, False{}, False{}}
            case 1n+r:
              Out{i, hit.cls(h, s, k, n), Nat.is_lt(Nat.min(p, 1n+r), h), big}
        case Skip{why}:
          Out{i, skip.cls(why, rem), False{}, False{}}

def left(e: Ent, +p: Nat, +rem: Nat) -> Nat:
  match e:
    case Ent{i, f}:
      match f:
        case Opened{+h, big}:
          Nat.sub(rem, Nat.min(h, Nat.min(p, rem)))
        case Skip{why}:
          rem

def seen.put(h: Nat, +n: Nat) -> Nat:
  match h:
    case 0n:
      n
    case 1n+g:
      1n+n

def seen(e: Ent, rem: Nat, +n: Nat) -> Nat:
  match e:
    case Ent{i, f}:
      match f:
        case Opened{h, big}:
          match rem:
            case 0n:
              n
            case 1n+r:
              seen.put(h, n)
        case Skip{why}:
          n

def run(es: List<&2, Ent>, +p: Nat, +s: Nat, +k: Nat, +rem: Nat, +n: Nat) -> List<&2, Out>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      out(e, p, s, k, rem, n) <> run(rest, p, s, k, left(e, p, rem), seen(e, rem, n))

def kept(e: Ent, +p: Nat, +rem: Nat) -> Nat:
  match e:
    case Ent{i, f}:
      match f:
        case Opened{h, big}:
          Nat.min(h, Nat.min(p, rem))
        case Skip{why}:
          0n

def keeps(es: List<&2, Ent>, +p: Nat, +rem: Nat) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      kept(e, p, rem) <> keeps(rest, p, left(e, p, rem))

type Range is Data:
  Range{start: Nat, stop: Maybe<&2, Nat>}

def reach(r: Range, +base: Nat) -> Nat:
  match r:
    case Range{a, z}:
      match z:
        case None{}:
          Nat.add(Nat.sub(a, 1n), base)
        case Some{e}:
          e

def reach.top(rs: List<&2, Range>, +base: Nat) -> Nat:
  match rs:
    case Nil{}:
      0n
    case r <> t:
      Nat.max(reach(r, base), reach.top(t, base))

def fetch(rs: List<&2, Range>, +p: Nat, +rem: Nat, +maxb: Nat) -> Nat:
  match rs:
    case Nil{}:
      1n+Nat.min(p, rem)
    case r <> t:
      Nat.max(1n+p, Nat.min(reach.top(r <> t, 1n+p), 1n+maxb))

type Count is Data:
  Count{no_match: Nat, shown: Nat, paged_out: Nat, not_searched: Nat, binary: Nat, unreadable: Nat, excluded: Nat, symlink: Nat, walk_error: Nat, partial: Nat}

def Count.zero() -> Count:
  Count{0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n}

def sum(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      Nat.add(x, sum(rest))

def Count.total(c: Count) -> Nat:
  match c:
    case Count{a, b, d, e, f, g, h, i, j, pa}:
      sum([a, b, d, e, f, g, h, i, j])

def Count.part(pa: Bool, c: Count) -> Count:
  match pa:
    case False{}:
      c
    case True{}:
      match c:
        case Count{a, b, d, e, f, g, h, i, j, q}:
          Count{a, b, d, e, f, g, h, i, j, 1n+q}

def Count.add(c: Count, x: Class) -> Count:
  match c:
    case Count{a, b, d, e, f, g, h, i, j, pa}:
      match x:
        case NoMatch{}:
          Count{1n+a, b, d, e, f, g, h, i, j, pa}
        case Shown{}:
          Count{a, 1n+b, d, e, f, g, h, i, j, pa}
        case PagedOut{}:
          Count{a, b, 1n+d, e, f, g, h, i, j, pa}
        case Unsearched{}:
          Count{a, b, d, 1n+e, f, g, h, i, j, pa}
        case Skipped{w}:
          match w:
            case Binary{}:
              Count{a, b, d, e, 1n+f, g, h, i, j, pa}
            case Unreadable{}:
              Count{a, b, d, e, f, 1n+g, h, i, j, pa}
            case Excluded{}:
              Count{a, b, d, e, f, g, 1n+h, i, j, pa}
            case Link{}:
              Count{a, b, d, e, f, g, h, 1n+i, j, pa}
            case Broken{}:
              Count{a, b, d, e, f, g, h, i, 1n+j, pa}

def account(os: List<&2, Out>) -> Count:
  match os:
    case Nil{}:
      Count.zero()
    case o <> rest:
      match o:
        case Out{i, c, t, pa}:
          Count.part(pa, Count.add(account(rest), c))

type Note is Data:
  NSkip{why: Reason}
  NPartial{}
  NUnsearched{}

def Note.count(c: Count, n: Note) -> Nat:
  match c:
    case Count{a, b, d, e, f, g, h, i, j, pa}:
      match n:
        case NSkip{w}:
          match w:
            case Binary{}:
              f
            case Unreadable{}:
              g
            case Excluded{}:
              h
            case Link{}:
              i
            case Broken{}:
              j
        case NPartial{}:
          pa
        case NUnsearched{}:
          e

def Reason.same(a: Reason, b: Reason) -> Bool:
  match a b:
    case Binary{} Binary{}:
      True{}
    case Unreadable{} Unreadable{}:
      True{}
    case Excluded{} Excluded{}:
      True{}
    case Link{} Link{}:
      True{}
    case Broken{} Broken{}:
      True{}
    case x y:
      False{}

def Note.cls(n: Note, c: Class, pa: Bool) -> Bool:
  match n:
    case NSkip{w}:
      match c:
        case Skipped{v}:
          Reason.same(w, v)
        case x:
          False{}
    case NPartial{}:
      pa
    case NUnsearched{}:
      match c:
        case Unsearched{}:
          True{}
        case x:
          False{}

def Note.of(o: Out, n: Note) -> Bool:
  match o:
    case Out{i, c, t, pa}:
      Note.cls(n, c, pa)

def noted(+n: Note, os: List<&2, Out>) -> Bool:
  match os:
    case Nil{}:
      False{}
    case +o <> rest:
      Bool.or(Note.of(o, n), noted(n, rest))

def cut.put(i: Nat, c: Class, t: Bool, rest: List<&2, Nat>) -> List<&2, Nat>:
  match c:
    case Shown{}:
      match t:
        case True{}:
          i <> rest
        case False{}:
          rest
    case x:
      rest

def cuts(os: List<&2, Out>) -> List<&2, Nat>:
  match os:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Out{i, c, t, pa}:
          cut.put(i, c, t, cuts(rest))

def mem(+n: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, n), mem(n, rest))

def nodup(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> +rest:
      Bool.and(Bool.not(mem(x, rest)), nodup(rest))

def rr.bit(has: Bool, b: Nat) -> Nat:
  match has:
    case True{}:
      match b:
        case 0n:
          0n
        case 1n+c:
          1n
    case False{}:
      0n

def rr.give(cs: List<&2, Nat>, +r: Nat, +b: Nat) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      +g = rr.bit(Nat.is_lt(r, c), b)
      g <> rr.give(t, r, Nat.sub(b, g))

def rr.zeros(cs: List<&2, Nat>) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      0n <> rr.zeros(t)

def rr.add(xs: List<&2, Nat>, ys: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> xt:
      match ys:
        case Nil{}:
          Nil{}
        case y <> yt:
          Nat.add(x, y) <> rr.add(xt, yt)

def rr.top(cs: List<&2, Nat>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case c <> t:
      Nat.max(c, rr.top(t))

def rr.go(f: Nat, +cs: List<&2, Nat>, +r: Nat, +b: Nat) -> List<&2, Nat>:
  match f:
    case 0n:
      rr.zeros(cs)
    case 1n+g:
      match b:
        case 0n:
          rr.zeros(cs)
        case 1n+c:
          +gs = rr.give(cs, r, 1n+c)
          rr.add(gs, rr.go(g, cs, 1n+r, Nat.sub(1n+c, sum(gs))))

def rr.one(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def rr.act(cs: List<&2, Nat>, +r: Nat) -> Nat:
  match cs:
    case Nil{}:
      0n
    case c <> t:
      Nat.add(rr.one(Nat.is_lt(r, c)), rr.act(t, r))

def rr.gap(cs: List<&2, Nat>, +r: Nat, +d: Nat) -> Nat:
  match cs:
    case Nil{}:
      d
    case +c <> t:
      rr.gap(t, r, Bool.pick(Nat, Nat.is_lt(r, c), Nat.min(d, Nat.sub(c, r)), d))

def rr.clear(cs: List<&2, Nat>, +r: Nat, +d: Nat) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case +c <> t:
      Bool.and(Bool.or(Nat.is_le(c, r), Nat.is_le(Nat.add(r, d), c)), rr.clear(t, r, d))

def rr.block(cs: List<&2, Nat>, +r: Nat, +d: Nat) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      Nat.min(Nat.sub(c, r), d) <> rr.block(t, r, d)

def rr.jump(+f: Nat, +cs: List<&2, Nat>, +r: Nat, +b: Nat) -> Nat:
  Nat.min(rr.gap(cs, r, f), Nat.div(b, Nat.max(rr.act(cs, r), 1n)))

def rr.ok(+f: Nat, +cs: List<&2, Nat>, +r: Nat, +b: Nat, +d: Nat) -> Bool:
  Bool.and(Nat.is_lt(0n, d), Bool.and(Nat.is_le(d, f), Bool.and(Nat.is_le(Nat.mul(d, rr.act(cs, r)), b), rr.clear(cs, r, d))))

def rr.fast(fuel: Nat, ok: Bool, +f: Nat, +cs: List<&2, Nat>, +r: Nat, +b: Nat, +d: Nat) -> List<&2, Nat>:
  match fuel:
    case 0n:
      rr.go(f, cs, r, b)
    case 1n+k:
      match ok:
        case True{}:
          +f2 = Nat.sub(f, d)
          +r2 = Nat.add(r, d)
          +b2 = Nat.sub(b, Nat.mul(d, rr.act(cs, r)))
          +d2 = rr.jump(f2, cs, r2, b2)
          rr.add(rr.block(cs, r, d), rr.fast(k, rr.ok(f2, cs, r2, b2, d2), f2, cs, r2, b2, d2))
        case False{}:
          rr.go(f, cs, r, b)

def rr(+cs: List<&2, Nat>, +l: Nat) -> List<&2, Nat>:
  +f = rr.top(cs)
  +d = rr.jump(f, cs, 0n, l)
  rr.fast(2n+List.length(&2, Nat, cs), rr.ok(f, cs, 0n, l, d), f, cs, 0n, l, d)

def rr.over(cs: List<&2, Nat>, +l: Nat) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case +c <> t:
      Bool.or(Nat.is_lt(l, c), rr.over(t, Nat.sub(l, c)))

def rr.cut(cs: List<&2, Nat>, +l: Nat) -> Bool:
  rr.over(cs, l)
