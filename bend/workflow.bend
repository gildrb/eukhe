import Base

type Pool is Data:
  Pool{taken: Nat, left: Nat}

def take(p: Pool) -> Pool:
  match p:
    case Pool{t, l}:
      match l:
        case 0n:
          Pool{t, 0n}
        case 1n+m:
          Pool{1n+t, m}

def can_take(p: Pool) -> Bool:
  match p:
    case Pool{t, l}:
      match l:
        case 0n:
          False{}
        case 1n+m:
          True{}

type Sts is Data:
  Queued{}
  Running{}
  Finished{}
  Erred{}
  Cancelled{}
  Cached{}

type Row is Data:
  Row{key: Nat, s: Sts}

type Admit is Data:
  Ended{}
  Reattach{}
  Reuse{i: Nat}
  Spawn{}
  Refused{}

def serves(s: Sts) -> Bool:
  match s:
    case Queued{}:
      False{}
    case Running{}:
      False{}
    case Finished{}:
      True{}
    case Erred{}:
      False{}
    case Cancelled{}:
      False{}
    case Cached{}:
      True{}

def again(s: Sts) -> Admit:
  match s:
    case Queued{}:
      Reattach{}
    case Running{}:
      Reattach{}
    case Finished{}:
      Ended{}
    case Erred{}:
      Ended{}
    case Cancelled{}:
      Ended{}
    case Cached{}:
      Ended{}

def found.at(hit: Bool, i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{i}
    case False{}:
      rest

def found(rs: List<&2, Row>, +k: Nat, i: Nat) -> Maybe<&2, Nat>:
  match rs:
    case Nil{}:
      None{}
    case Row{key, s} <> rest:
      +j = i
      found.at(Bool.and(Nat.is_eq(k, key), serves(s)), j, found(rest, k, 1n+j))

def admit.take(ok: Bool, p: Pool) -> Admit & Pool:
  match ok:
    case True{}:
      (Spawn{}, take(p))
    case False{}:
      (Refused{}, p)

def admit.fresh(hit: Maybe<&2, Nat>, +p: Pool) -> Admit & Pool:
  match hit:
    case Some{i}:
      (Reuse{i}, p)
    case None{}:
      admit.take(can_take(p), p)

def admit(prior: Maybe<&2, Sts>, +k: Nat, rs: List<&2, Row>, p: Pool) -> Admit & Pool:
  match prior:
    case Some{s}:
      (again(s), p)
    case None{}:
      admit.fresh(found(rs, k, 0n), p)

type Limits is Data:
  Limits{conc: Nat, max: Nat}

def capped(le: Bool, c: Nat, cap: Nat) -> Nat:
  match le:
    case True{}:
      c
    case False{}:
      cap

def effective(l: Limits, cap: Nat) -> Limits:
  match l:
    case Limits{+c, m}:
      match cap:
        case 0n:
          Limits{c, m}
        case 1n++x:
          Limits{capped(Nat.is_le(c, 1n+x), c, 1n+x), m}

type Ev is Data:
  Ask{}
  Settle{}

def pool(cap: Nat) -> Pool:
  Pool{0n, cap}

def give(p: Pool) -> Pool:
  match p:
    case Pool{t, l}:
      match t:
        case 0n:
          Pool{0n, l}
        case 1n+s:
          Pool{s, 1n+l}

def step(e: Ev, p: Pool) -> Pool:
  match e:
    case Ask{}:
      take(p)
    case Settle{}:
      give(p)

def run(es: List<&2, Ev>, p: Pool) -> Pool:
  match es:
    case Nil{}:
      p
    case e <> rest:
      run(rest, step(e, p))

def size(p: Pool) -> Nat:
  match p:
    case Pool{t, l}:
      Nat.add(t, l)

def spawns(n: Nat, p: Pool) -> Pool:
  match n:
    case 0n:
      p
    case 1n+m:
      spawns(m, take(p))

def cost.go(hit: Bool) -> Nat:
  match hit:
    case True{}:
      0n
    case False{}:
      1n

def member(+k: Nat, cache: List<&2, Nat>) -> Bool:
  match cache:
    case Nil{}:
      False{}
    case c <> rest:
      Bool.or(Nat.is_eq(k, c), member(k, rest))

def cost(+k: Nat, cache: List<&2, Nat>) -> Nat:
  cost.go(member(k, cache))

def resumed(+cache: List<&2, Nat>, keys: List<&2, Nat>) -> Nat:
  match keys:
    case Nil{}:
      0n
    case k <> rest:
      Nat.add(cost(k, cache), resumed(cache, rest))

type Out is Data:
  Answer{n: Nat}
  Failed{}

def cat(xs: List<&2, Out>, ys: List<&2, Out>) -> List<&2, Out>:
  match xs:
    case Nil{}:
      ys
    case x <> rest:
      x <> cat(rest, ys)

def rcat(xs: List<&2, Maybe<&2, Nat>>, ys: List<&2, Maybe<&2, Nat>>) -> List<&2, Maybe<&2, Nat>>:
  match xs:
    case Nil{}:
      ys
    case x <> rest:
      x <> rcat(rest, ys)

def result(o: Out) -> Maybe<&2, Nat>:
  match o:
    case Answer{n}:
      Some{n}
    case Failed{}:
      None{}

def results(os: List<&2, Out>) -> List<&2, Maybe<&2, Nat>>:
  match os:
    case Nil{}:
      Nil{}
    case o <> rest:
      result(o) <> results(rest)
