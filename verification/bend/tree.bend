import Base

type Ent is Data:
  Ent{k: Nat, p: Nat, v: Nat}

type Op is Data:
  Put{k: Nat, p: Nat, v: Nat}
  Del{k: Nat}

type Rec is Data:
  Do{op: Op}
  Rewind{ops: List<&2, Op>}

def Ent.k(e: Ent) -> Nat:
  match e:
    case Ent{k, p, v}:
      k

def Ent.p(e: Ent) -> Nat:
  match e:
    case Ent{k, p, v}:
      p

def Ent.v(e: Ent) -> Nat:
  match e:
    case Ent{k, p, v}:
      v

def Ent.eq(a: Ent, b: Ent) -> Bool:
  match a b:
    case Ent{ak, ap, av} Ent{bk, bp, bv}:
      Bool.and(Nat.is_eq(ak, bk), Bool.and(Nat.is_eq(ap, bp), Nat.is_eq(av, bv)))

def Op.k(o: Op) -> Nat:
  match o:
    case Put{k, p, v}:
      k
    case Del{k}:
      k

def key.at(+t: List<&2, Ent>, +x: Nat) -> Bool:
  match t:
    case Nil{}:
      False{}
    case e <> rest:
      Nat.is_eq(Ent.k(e), x)

def get.go(t: List<&2, Ent>, +x: Nat, hit: Bool) -> Maybe<&2, Ent>:
  match t:
    case Nil{}:
      None{}
    case e <> +rest:
      match hit:
        case True{}:
          Some{e}
        case False{}:
          get.go(rest, x, key.at(rest, x))

def get(+t: List<&2, Ent>, +x: Nat) -> Maybe<&2, Ent>:
  get.go(t, x, key.at(t, x))

def has(+t: List<&2, Ent>, +x: Nat) -> Bool:
  Maybe.is_some(&2, Ent, get(t, x))

def same(a: Maybe<&2, Ent>, b: Maybe<&2, Ent>) -> Bool:
  match a b:
    case None{} None{}:
      True{}
    case None{} Some{y}:
      False{}
    case Some{x} None{}:
      False{}
    case Some{x} Some{y}:
      Ent.eq(x, y)

def first(+x: Nat, +t: List<&2, Ent>) -> Cmp:
  match t:
    case Nil{}:
      LT{}
    case e <> rest:
      Nat.cmp(x, Ent.k(e))

def set.go(t: List<&2, Ent>, +e: Ent, c: Cmp) -> List<&2, Ent>:
  match t:
    case Nil{}:
      [e]
    case +h <> +rest:
      match c:
        case LT{}:
          e <> h <> rest
        case EQ{}:
          e <> rest
        case GT{}:
          h <> set.go(rest, e, first(Ent.k(e), rest))

def set(+t: List<&2, Ent>, +e: Ent) -> List<&2, Ent>:
  set.go(t, e, first(Ent.k(e), t))

def unset.go(t: List<&2, Ent>, +x: Nat, hit: Bool) -> List<&2, Ent>:
  match t:
    case Nil{}:
      Nil{}
    case e <> +rest:
      match hit:
        case True{}:
          unset.go(rest, x, key.at(rest, x))
        case False{}:
          e <> unset.go(rest, x, key.at(rest, x))

def unset(+t: List<&2, Ent>, +x: Nat) -> List<&2, Ent>:
  unset.go(t, x, key.at(t, x))

def ok(+t: List<&2, Ent>, +k: Nat, +p: Nat) -> Bool:
  Bool.and(Nat.is_lt(p, k), Bool.or(Nat.is_eq(p, 0n), has(t, p)))

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

def gone.at(+t: List<&2, Ent>, +gone: List<&2, Nat>) -> Bool:
  match t:
    case Nil{}:
      False{}
    case +e <> rest:
      Bool.or(elem(gone, Ent.k(e)), elem(gone, Ent.p(e)))

def prune.go(t: List<&2, Ent>, +gone: List<&2, Nat>, hit: Bool) -> List<&2, Ent>:
  match t:
    case Nil{}:
      Nil{}
    case +e <> +rest:
      match hit:
        case True{}:
          prune.go(rest, Ent.k(e) <> gone, gone.at(rest, Ent.k(e) <> gone))
        case False{}:
          e <> prune.go(rest, gone, gone.at(rest, gone))

def prune(+t: List<&2, Ent>, +x: Nat) -> List<&2, Ent>:
  prune.go(t, [x], gone.at(t, [x]))

def put.at(good: Bool, +t: List<&2, Ent>, +e: Ent) -> List<&2, Ent>:
  match good:
    case True{}:
      set(t, e)
    case False{}:
      t

def step(+t: List<&2, Ent>, o: Op) -> List<&2, Ent>:
  match o:
    case Put{+k, +p, v}:
      put.at(ok(t, k, p), t, Ent{k, p, v})
    case Del{x}:
      match x:
        case 0n:
          t
        case 1n+y:
          prune(t, 1n+y)

def exact(+t: List<&2, Ent>, o: Op) -> List<&2, Ent>:
  match o:
    case Put{k, p, v}:
      set(t, Ent{k, p, v})
    case Del{x}:
      unset(t, x)

def patch(ops: List<&2, Op>, t: List<&2, Ent>) -> List<&2, Ent>:
  match ops:
    case Nil{}:
      t
    case o <> rest:
      patch(rest, exact(t, o))

def above(+k: Nat, +t: List<&2, Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case e <> rest:
      Nat.is_lt(k, Ent.k(e))

def sorted(t: List<&2, Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case +e <> +rest:
      Bool.and(above(Ent.k(e), rest), sorted(rest))

def rooted.go(t: List<&2, Ent>, +all: List<&2, Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(ok(all, Ent.k(e), Ent.p(e)), rooted.go(rest, all))

def rooted(+t: List<&2, Ent>) -> Bool:
  rooted.go(t, t)

def sound(+t: List<&2, Ent>) -> Bool:
  Bool.and(sorted(t), rooted(t))

def keep.at(good: Bool, t: List<&2, Ent>, n: List<&2, Ent>) -> List<&2, Ent>:
  match good:
    case True{}:
      n
    case False{}:
      t

def apply(+t: List<&2, Ent>, r: Rec) -> List<&2, Ent>:
  match r:
    case Do{o}:
      step(t, o)
    case Rewind{ops}:
      +n = patch(ops, t)
      keep.at(sound(n), t, n)

def go(rs: List<&2, Rec>, t: List<&2, Ent>) -> List<&2, Ent>:
  match rs:
    case Nil{}:
      t
    case r <> rest:
      go(rest, apply(t, r))

def replay(rs: List<&2, Rec>) -> List<&2, Ent>:
  go(rs, Nil{})

def held.at(+a: List<&2, Ent>, +b: List<&2, Ent>) -> Bool:
  match a:
    case Nil{}:
      False{}
    case e <> rest:
      has(b, Ent.k(e))

def dels.go(a: List<&2, Ent>, +b: List<&2, Ent>, hit: Bool) -> List<&2, Op>:
  match a:
    case Nil{}:
      Nil{}
    case +e <> +rest:
      match hit:
        case True{}:
          dels.go(rest, b, held.at(rest, b))
        case False{}:
          Del{Ent.k(e)} <> dels.go(rest, b, held.at(rest, b))

def dels(+a: List<&2, Ent>, +b: List<&2, Ent>) -> List<&2, Op>:
  dels.go(a, b, held.at(a, b))

def kept.at(+a: List<&2, Ent>, +b: List<&2, Ent>) -> Bool:
  match b:
    case Nil{}:
      False{}
    case +e <> rest:
      same(get(a, Ent.k(e)), Some{e})

def puts.go(+a: List<&2, Ent>, b: List<&2, Ent>, hit: Bool) -> List<&2, Op>:
  match b:
    case Nil{}:
      Nil{}
    case +e <> +rest:
      match hit:
        case True{}:
          puts.go(a, rest, kept.at(a, rest))
        case False{}:
          Put{Ent.k(e), Ent.p(e), Ent.v(e)} <> puts.go(a, rest, kept.at(a, rest))

def puts(+a: List<&2, Ent>, +b: List<&2, Ent>) -> List<&2, Op>:
  puts.go(a, b, kept.at(a, b))

def diff(+a: List<&2, Ent>, +b: List<&2, Ent>) -> List<&2, Op>:
  List.append(&2, Op, dels(a, b), puts(a, b))

def changed(+a: List<&2, Ent>, +b: List<&2, Ent>, ops: List<&2, Op>) -> Bool:
  match ops:
    case Nil{}:
      True{}
    case +o <> rest:
      Bool.and(Bool.not(same(get(a, Op.k(o)), get(b, Op.k(o)))), changed(a, b, rest))

def only_below(t: List<&2, Ent>, +x: Nat, +r: List<&2, Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(Bool.or(has(r, Ent.k(e)), Bool.or(Nat.is_eq(Ent.k(e), x), Bool.and(Bool.not(Nat.is_eq(Ent.p(e), 0n)), Bool.not(has(r, Ent.p(e)))))), only_below(rest, x, r))

def within(r: List<&2, Ent>, +t: List<&2, Ent>) -> Bool:
  match r:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(same(get(t, Ent.k(e)), Some{e}), within(rest, t))

type KMap is Data:
  KNil{}
  KOne{e: Ent}
  KFork{mid: Nat, mp: Nat, l: KMap, r: KMap}

def KMap.mp(+m: KMap) -> Nat:
  match m:
    case KNil{}:
      0n
    case KOne{e}:
      Ent.p(e)
    case KFork{mid, mp, l, r}:
      mp

def KMap.fork(+mid: Nat, +l: KMap, +r: KMap) -> KMap:
  KFork{mid, Nat.max(KMap.mp(l), KMap.mp(r)), l, r}

def KMap.read(m: KMap) -> List<&2, Ent>:
  match m:
    case KNil{}:
      Nil{}
    case KOne{e}:
      [e]
    case KFork{mid, mp, l, r}:
      List.append(&2, Ent, KMap.read(l), KMap.read(r))

def KMap.onto(m: KMap, acc: List<&2, Ent>) -> List<&2, Ent>:
  match m:
    case KNil{}:
      acc
    case KOne{e}:
      e <> acc
    case KFork{mid, mp, l, r}:
      KMap.onto(l, KMap.onto(r, acc))

def KMap.at(+m: KMap, +x: Nat) -> Bool:
  match m:
    case KNil{}:
      False{}
    case KOne{e}:
      Nat.is_eq(Ent.k(e), x)
    case KFork{mid, mp, l, r}:
      Nat.is_lt(x, mid)

def KMap.get.go(m: KMap, +x: Nat, b: Bool) -> Maybe<&2, Ent>:
  match m b:
    case KNil{} True{}:
      None{}
    case KNil{} False{}:
      None{}
    case KOne{e} True{}:
      Some{e}
    case KOne{e} False{}:
      None{}
    case KFork{mid, mp, +l, r} True{}:
      KMap.get.go(l, x, KMap.at(l, x))
    case KFork{mid, mp, l, +r} False{}:
      KMap.get.go(r, x, KMap.at(r, x))

def KMap.get(+m: KMap, +x: Nat) -> Maybe<&2, Ent>:
  KMap.get.go(m, x, KMap.at(m, x))

def KMap.has(+m: KMap, +x: Nat) -> Bool:
  Maybe.is_some(&2, Ent, KMap.get(m, x))

def KMap.half(hs: List<&2, Nat>) -> Nat:
  match hs:
    case Nil{}:
      0n
    case h <> rest:
      h

def KMap.below(hs: List<&2, Nat>) -> List<&2, Nat>:
  match hs:
    case Nil{}:
      Nil{}
    case h <> rest:
      rest

def KMap.split(+a: Ent, +b: Ent, lt: Bool) -> KMap:
  match lt:
    case True{}:
      KMap.fork(Ent.k(b), KOne{a}, KOne{b})
    case False{}:
      KMap.fork(Ent.k(a), KOne{b}, KOne{a})

def KMap.two(hs: List<&2, Nat>, +lo: Nat, +a: Ent, +b: Ent, ca: Bool, cb: Bool) -> KMap:
  match hs:
    case Nil{}:
      KMap.split(a, b, Nat.is_lt(Ent.k(a), Ent.k(b)))
    case +h <> +rest:
      match ca cb:
        case True{} True{}:
          +g = KMap.half(rest)
          KMap.fork(Nat.add(lo, h), KMap.two(rest, lo, a, b, Nat.is_lt(Ent.k(a), Nat.add(lo, g)), Nat.is_lt(Ent.k(b), Nat.add(lo, g))), KNil{})
        case True{} False{}:
          KMap.fork(Nat.add(lo, h), KOne{a}, KOne{b})
        case False{} True{}:
          KMap.fork(Nat.add(lo, h), KOne{b}, KOne{a})
        case False{} False{}:
          +g = KMap.half(rest)
          +n = Nat.add(lo, h)
          KMap.fork(n, KNil{}, KMap.two(rest, n, a, b, Nat.is_lt(Ent.k(a), Nat.add(n, g)), Nat.is_lt(Ent.k(b), Nat.add(n, g))))

def KMap.put(m: KMap, +hs: List<&2, Nat>, +lo: Nat, +e: Ent, b: Bool) -> KMap:
  match m b:
    case KNil{} True{}:
      KOne{e}
    case KNil{} False{}:
      KOne{e}
    case KOne{f} True{}:
      KOne{e}
    case KOne{+f} False{}:
      KMap.two(hs, lo, f, e, Nat.is_lt(Ent.k(f), Nat.add(lo, KMap.half(hs))), Nat.is_lt(Ent.k(e), Nat.add(lo, KMap.half(hs))))
    case KFork{mid, mp, +l, r} True{}:
      KMap.fork(mid, KMap.put(l, KMap.below(hs), lo, e, KMap.at(l, Ent.k(e))), r)
    case KFork{+mid, mp, l, +r} False{}:
      KMap.fork(mid, l, KMap.put(r, KMap.below(hs), mid, e, KMap.at(r, Ent.k(e))))

def KMap.set(+m: KMap, +hs: List<&2, Nat>, +e: Ent) -> KMap:
  KMap.put(m, hs, 0n, e, KMap.at(m, Ent.k(e)))

def KMap.unset(m: KMap, +x: Nat, b: Bool) -> KMap:
  match m b:
    case KNil{} True{}:
      KNil{}
    case KNil{} False{}:
      KNil{}
    case KOne{e} True{}:
      KNil{}
    case KOne{e} False{}:
      KOne{e}
    case KFork{mid, mp, +l, r} True{}:
      KMap.fork(mid, KMap.unset(l, x, KMap.at(l, x)), r)
    case KFork{mid, mp, l, +r} False{}:
      KMap.fork(mid, l, KMap.unset(r, x, KMap.at(r, x)))

def KMap.del(+m: KMap, +x: Nat) -> KMap:
  KMap.unset(m, x, KMap.at(m, x))

def KMap.drop(ks: List<&2, Nat>, m: KMap) -> KMap:
  match ks:
    case Nil{}:
      m
    case k <> rest:
      KMap.drop(rest, KMap.del(m, k))

def KMap.gl(+m: KMap, +x: Nat) -> Bool:
  match m:
    case KNil{}:
      True{}
    case KOne{e}:
      Bool.or(Nat.is_eq(Ent.k(e), x), Bool.not(Nat.is_lt(Ent.p(e), x)))
    case KFork{mid, mp, l, r}:
      Bool.or(Nat.is_lt(x, mid), Bool.not(Nat.is_lt(KMap.mp(l), x)))

def KMap.gr(+m: KMap, +x: Nat) -> Bool:
  match m:
    case KNil{}:
      True{}
    case KOne{e}:
      True{}
    case KFork{mid, mp, l, r}:
      Bool.or(Bool.not(Nat.is_lt(x, mid)), Bool.not(Nat.is_lt(KMap.mp(r), x)))

def KMap.ups(m: KMap, +x: Nat, acc: List<&2, Ent>, gl: Bool, gr: Bool) -> List<&2, Ent>:
  match m gl gr:
    case KNil{} _ _:
      acc
    case KOne{e} True{} _:
      e <> acc
    case KOne{e} False{} _:
      acc
    case KFork{mid, mp, +l, +r} True{} True{}:
      KMap.ups(l, x, KMap.ups(r, x, acc, KMap.gl(r, x), KMap.gr(r, x)), KMap.gl(l, x), KMap.gr(l, x))
    case KFork{mid, mp, +l, r} True{} False{}:
      KMap.ups(l, x, acc, KMap.gl(l, x), KMap.gr(l, x))
    case KFork{mid, mp, l, +r} False{} True{}:
      KMap.ups(r, x, acc, KMap.gl(r, x), KMap.gr(r, x))
    case KFork{mid, mp, l, r} False{} False{}:
      acc

def gone.of(+hs: List<&2, Nat>, +g: KMap, +k: Nat) -> KMap:
  KMap.set(g, hs, Ent{k, 0n, 0n})

def gone.in(+s: List<&2, Ent>, +g: KMap) -> Bool:
  match s:
    case Nil{}:
      False{}
    case +e <> rest:
      Bool.or(KMap.has(g, Ent.k(e)), KMap.has(g, Ent.p(e)))

def drops.s(s: List<&2, Ent>, +hs: List<&2, Nat>, +g: KMap, hit: Bool) -> List<&2, Nat>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> +rest:
      match hit:
        case True{}:
          +g2 = gone.of(hs, g, Ent.k(e))
          Ent.k(e) <> drops.s(rest, hs, g2, gone.in(rest, g2))
        case False{}:
          drops.s(rest, hs, g, gone.in(rest, g))

def drops(+s: List<&2, Ent>, +hs: List<&2, Nat>, +x: Nat) -> List<&2, Nat>:
  +g = gone.of(hs, KNil{}, x)
  drops.s(s, hs, g, gone.in(s, g))

def KMap.exact(+m: KMap, +hs: List<&2, Nat>, o: Op) -> KMap:
  match o:
    case Put{k, p, v}:
      KMap.set(m, hs, Ent{k, p, v})
    case Del{x}:
      KMap.del(m, x)

def KMap.patch(ops: List<&2, Op>, +hs: List<&2, Nat>, m: KMap) -> KMap:
  match ops:
    case Nil{}:
      m
    case o <> rest:
      KMap.patch(rest, hs, KMap.exact(m, hs, o))

def KMap.hangs(s: List<&2, Ent>, +m: KMap) -> Bool:
  match s:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(Bool.and(Nat.is_lt(Ent.p(e), Ent.k(e)), Bool.or(Nat.is_eq(Ent.p(e), 0n), KMap.has(m, Ent.p(e)))), KMap.hangs(rest, m))

type Eff is Data:
  Start{k: Nat}
  Stop{k: Nat}
  Restore{k: Nat}

type Ans is Data:
  Kept{}
  Took{}
  Cut{keys: List<&2, Nat>}
  Effects{es: List<&2, Eff>}
  Nodes{es: List<&2, Ent>}

def put.ans(good: Bool, +m: KMap, +hs: List<&2, Nat>, +e: Ent) -> KMap & Ans:
  match good:
    case True{}:
      (KMap.set(m, hs, e), Took{})
    case False{}:
      (m, Kept{})

def keep.ans(good: Bool, m: KMap, n: KMap) -> KMap & Ans:
  match good:
    case True{}:
      (n, Took{})
    case False{}:
      (m, Kept{})

def cut.ans(m: KMap, +ks: List<&2, Nat>) -> KMap & Ans:
  (KMap.drop(ks, m), Cut{ks})

def del.ans(+m: KMap, +hs: List<&2, Nat>, x: Nat) -> KMap & Ans:
  match x:
    case 0n:
      (m, Kept{})
    case 1n++y:
      cut.ans(m, drops(KMap.ups(m, 1n+y, Nil{}, KMap.gl(m, 1n+y), KMap.gr(m, 1n+y)), hs, 1n+y))

def KMap.rec(+m: KMap, +hs: List<&2, Nat>, r: Rec) -> KMap & Ans:
  match r:
    case Do{o}:
      match o:
        case Put{+k, +p, v}:
          put.ans(Bool.and(Nat.is_lt(p, k), Bool.or(Nat.is_eq(p, 0n), KMap.has(m, p))), m, hs, Ent{k, p, v})
        case Del{x}:
          del.ans(m, hs, x)
    case Rewind{ops}:
      +n = KMap.patch(ops, hs, m)
      keep.ans(KMap.hangs(KMap.onto(n, Nil{}), n), m, n)

def KMap.go(rs: List<&2, Rec>, +hs: List<&2, Nat>, m: KMap) -> KMap:
  match rs:
    case Nil{}:
      m
    case r <> rest:
      KMap.go(rest, hs, Pair.fst(KMap, Ans, KMap.rec(m, hs, r)))

def below.at(+s: List<&2, Ent>, +k: Nat) -> Bool:
  match s:
    case Nil{}:
      False{}
    case e <> rest:
      Nat.is_lt(Ent.k(e), k)

def from.go(s: List<&2, Ent>, +k: Nat, lo: Bool) -> List<&2, Ent>:
  match s:
    case Nil{}:
      Nil{}
    case +e <> +rest:
      match lo:
        case True{}:
          from.go(rest, k, below.at(rest, k))
        case False{}:
          e <> rest

def from.k(+s: List<&2, Ent>, +k: Nat) -> List<&2, Ent>:
  from.go(s, k, below.at(s, k))

def dels.m.at(hit: Bool, +k: Nat, rest: List<&2, Op>) -> List<&2, Op>:
  match hit:
    case True{}:
      rest
    case False{}:
      Del{k} <> rest

def dels.m(a: List<&2, Ent>, +b: List<&2, Ent>) -> List<&2, Op>:
  match a:
    case Nil{}:
      Nil{}
    case +e <> rest:
      +c = from.k(b, Ent.k(e))
      dels.m.at(key.at(c, Ent.k(e)), Ent.k(e), dels.m(rest, c))

def head.same(+s: List<&2, Ent>, +e: Ent) -> Bool:
  match s:
    case Nil{}:
      False{}
    case f <> rest:
      Ent.eq(f, e)

def puts.m.at(hit: Bool, +e: Ent, rest: List<&2, Op>) -> List<&2, Op>:
  match hit:
    case True{}:
      rest
    case False{}:
      Put{Ent.k(e), Ent.p(e), Ent.v(e)} <> rest

def puts.m(b: List<&2, Ent>, +a: List<&2, Ent>) -> List<&2, Op>:
  match b:
    case Nil{}:
      Nil{}
    case +e <> rest:
      +c = from.k(a, Ent.k(e))
      puts.m.at(head.same(c, e), e, puts.m(rest, c))

def diff.m(+a: List<&2, Ent>, +b: List<&2, Ent>) -> List<&2, Op>:
  List.append(&2, Op, dels.m(a, b), puts.m(b, a))

def eff.put(held: Bool, k: Nat) -> Eff:
  match held:
    case True{}:
      Restore{k}
    case False{}:
      Start{k}

def effects(ops: List<&2, Op>, +m: KMap) -> List<&2, Eff>:
  match ops:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Del{k}:
          Stop{k} <> effects(rest, m)
        case Put{+k, p, v}:
          eff.put(KMap.has(m, k), k) <> effects(rest, m)

type St is Data:
  St{m: KMap, log: List<&2, Rec>, hs: List<&2, Nat>}

type Ask is Data:
  Note{r: Rec}
  Plan{n: Nat}
  Snap{n: Nat}

def St.note(log: List<&2, Rec>, +r: Rec, hs: List<&2, Nat>, ma: KMap & Ans) -> St & Ans:
  (m2, a) = ma
  (St{m2, r <> log, hs}, a)

def St.at(+log: List<&2, Rec>, +hs: List<&2, Nat>, n: Nat) -> KMap:
  KMap.go(List.take(&2, Rec, List.reverse(&2, Rec, log), n), hs, KNil{})

def core.step(s: St, q: Ask) -> St & Ans:
  match s:
    case St{+m, +log, +hs}:
      match q:
        case Note{+r}:
          St.note(log, r, hs, KMap.rec(m, hs, r))
        case Plan{n}:
          +a = KMap.onto(m, Nil{})
          (St{m, log, hs}, Effects{effects(diff.m(a, KMap.onto(St.at(log, hs, n), Nil{})), m)})
        case Snap{n}:
          (St{m, log, hs}, Nodes{KMap.onto(St.at(log, hs, n), Nil{})})

def core.start(hs: List<&2, Nat>) -> St:
  St{KNil{}, Nil{}, hs}

def core.feed.go(rs: List<&2, Rec>, s: St) -> St:
  match rs:
    case Nil{}:
      s
    case r <> rest:
      core.feed.go(rest, Pair.fst(St, Ans, core.step(s, Note{r})))

def core.feed(hs: List<&2, Nat>, rs: List<&2, Rec>) -> St:
  core.feed.go(rs, core.start(hs))

def St.m(s: St) -> KMap:
  match s:
    case St{m, log, hs}:
      m
